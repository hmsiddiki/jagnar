//! Stage V on Linux: V1 See and V2 Act for an X11 desktop (docs/PLAN-TASKS.md, "OWNER DECISION (2026-12-04)").
//!
//! - Pictures: the X server's own image of each monitor (RandR monitors), scaled here to `maxSide`.
//! - Windows: the window manager's list (EWMH: front first, title, program, minimized, maximized).
//! - Parts: the AT-SPI tree of the front windows over the accessibility bus (D-Bus); browsers and Electron apps build
//!   theirs once the desktop's accessibility is on, which a look turns on (`org.a11y.Status.IsEnabled`).
//! - Acts: XTest (mouse, keys, typing any language: a character missing from the keyboard is put on a spare key for
//!   the moment), windows through the window manager (EWMH messages).
//!
//! Wayland keeps other programs off the screen by design: there the answer says to choose the Xorg session at
//! sign-in. Places are X11 root pixels (the whole desktop, top left = 0,0).

use crate::screen::{Element, Look, Rect, Screen, Seen, Window, clip, worth_giving};
use crate::screen_act::{Act, Button, Chord, Key, STOPPED, parse_keys};
use base64::Engine;
use dbus::blocking::stdintf::org_freedesktop_dbus::Properties;
use serde_json::{Value, json};
use std::sync::Mutex;
use std::time::{Duration, Instant};
use x11rb::connection::Connection;
use x11rb::protocol::randr::ConnectionExt as _;
use x11rb::protocol::xproto::{
    AtomEnum, BUTTON_PRESS_EVENT, BUTTON_RELEASE_EVENT, ClientMessageEvent, ConnectionExt as _,
    EventMask, ImageFormat, KEY_PRESS_EVENT, KEY_RELEASE_EVENT, MOTION_NOTIFY_EVENT,
};
use x11rb::protocol::xtest::ConnectionExt as _;
use x11rb::rust_connection::RustConnection;

/// How long the parts of all front windows may take, and one accessibility call.
const PARTS_TIME: Duration = Duration::from_secs(6);
const CALL: Duration = Duration::from_millis(800);

pub const WAYLAND: &str = "This Linux desktop runs Wayland, which keeps other programs from seeing and using the \
screen. Sign out, choose the Xorg session at the sign-in screen (the gear by the password box, \"... on Xorg\"), and \
Jagnar can see and use it.";

pub const LOCKED: &str = "The screen is locked. The lock screen lets no program on, so unlock it and Jagnar goes on \
(while Jagnar works, it keeps the screen from locking itself).";

const NO_DESKTOP: &str = "This computer's Jagnar runs with nobody's desktop (started by the system, or nobody is \
signed in), so there is no screen to see or use. Sign in on the computer, and it can.";

// ---- The X server ----

struct X {
    c: RustConnection,
    root: u32,
}

fn wayland_only() -> bool {
    std::env::var("XDG_SESSION_TYPE").is_ok_and(|s| s == "wayland")
}

fn x() -> Result<X, String> {
    if wayland_only() {
        return Err(WAYLAND.into());
    }
    if std::env::var_os("DISPLAY").is_none() {
        return Err(NO_DESKTOP.into());
    }
    let (c, n) =
        x11rb::connect(None).map_err(|e| format!("The screen could not be reached: {e}"))?;
    let root = c.setup().roots[n].root;
    Ok(X { c, root })
}

impl X {
    fn atom(&self, name: &str) -> u32 {
        self.c
            .intern_atom(false, name.as_bytes())
            .ok()
            .and_then(|r| r.reply().ok())
            .map(|r| r.atom)
            .unwrap_or(0)
    }

    fn prop32(&self, win: u32, name: &str) -> Vec<u32> {
        let atom = self.atom(name);
        self.c
            .get_property(false, win, atom, AtomEnum::ANY, 0, 4096)
            .ok()
            .and_then(|r| r.reply().ok())
            .and_then(|r| r.value32().map(|v| v.collect()))
            .unwrap_or_default()
    }

    fn text(&self, win: u32, name: &str) -> String {
        let atom = self.atom(name);
        self.c
            .get_property(false, win, atom, AtomEnum::ANY, 0, 4096)
            .ok()
            .and_then(|r| r.reply().ok())
            .map(|r| {
                String::from_utf8_lossy(&r.value)
                    .trim_end_matches('\0')
                    .to_string()
            })
            .unwrap_or_default()
    }

    fn title(&self, win: u32) -> String {
        let t = self.text(win, "_NET_WM_NAME");
        if t.is_empty() {
            self.text(win, "WM_NAME")
        } else {
            t
        }
    }

    /// A window's place on the desktop without the shadow a client-drawn frame adds around it.
    fn rect(&self, win: u32) -> Option<Rect> {
        let g = self.c.get_geometry(win).ok()?.reply().ok()?;
        let t = self
            .c
            .translate_coordinates(win, self.root, 0, 0)
            .ok()?
            .reply()
            .ok()?;
        let mut r = Rect {
            x: i32::from(t.dst_x),
            y: i32::from(t.dst_y),
            width: i32::from(g.width),
            height: i32::from(g.height),
        };
        let gtk = self.prop32(win, "_GTK_FRAME_EXTENTS");
        if let [l, rt, top, bottom] = gtk[..] {
            r.x += l as i32;
            r.y += top as i32;
            r.width -= (l + rt) as i32;
            r.height -= (top + bottom) as i32;
        }
        Some(r)
    }

    fn sync(&self) {
        let _ = self.c.flush();
        let _ = self.c.get_input_focus().ok().and_then(|r| r.reply().ok());
    }

    fn message(&self, win: u32, kind: &str, data: [u32; 5]) -> Result<(), String> {
        let ev = ClientMessageEvent::new(32, win, self.atom(kind), data);
        self.c
            .send_event(
                false,
                self.root,
                EventMask::SUBSTRUCTURE_REDIRECT | EventMask::SUBSTRUCTURE_NOTIFY,
                ev,
            )
            .map_err(|e| e.to_string())?;
        self.sync();
        Ok(())
    }

    fn monitors(&self) -> Vec<(bool, Rect)> {
        let m = self
            .c
            .randr_get_monitors(self.root, true)
            .ok()
            .and_then(|r| r.reply().ok())
            .map(|r| {
                r.monitors
                    .iter()
                    .map(|m| {
                        (
                            m.primary,
                            Rect {
                                x: i32::from(m.x),
                                y: i32::from(m.y),
                                width: i32::from(m.width),
                                height: i32::from(m.height),
                            },
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .unwrap_or_default();
        if !m.is_empty() {
            return m;
        }
        let s = &self.c.setup().roots[0];
        vec![(
            true,
            Rect {
                x: 0,
                y: 0,
                width: i32::from(s.width_in_pixels),
                height: i32::from(s.height_in_pixels),
            },
        )]
    }

    fn pointer(&self) -> (i32, i32) {
        self.c
            .query_pointer(self.root)
            .ok()
            .and_then(|r| r.reply().ok())
            .map(|r| (i32::from(r.root_x), i32::from(r.root_y)))
            .unwrap_or((0, 0))
    }
}

/// Whether the desktop's screen locker is on (GNOME, then the freedesktop name other desktops use).
pub fn locked() -> bool {
    let Ok(c) = dbus::blocking::Connection::new_session() else {
        return false;
    };
    for (dest, path) in [
        ("org.gnome.ScreenSaver", "/org/gnome/ScreenSaver"),
        (
            "org.freedesktop.ScreenSaver",
            "/org/freedesktop/ScreenSaver",
        ),
    ] {
        let p = c.with_proxy(dest, path, CALL);
        if let Ok((on,)) = p.method_call::<(bool,), _, _, _>(dest, "GetActive", ()) {
            return on;
        }
    }
    false
}

// ---- V1 See ----

pub fn see(look: &Look) -> Result<Seen, String> {
    // Checked here so the answer comes at once.
    drop(x()?);
    let look = look.clone();
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let _ = tx.send(look_here(&look));
    });
    rx.recv_timeout(PARTS_TIME + Duration::from_secs(15))
        .map_err(|_| "The screen did not answer in time.".to_string())?
}

fn look_here(look: &Look) -> Result<Seen, String> {
    let x = x()?;
    let mut notes = Vec::new();
    if locked() {
        notes.push(
            "The screen is locked: the picture shows the lock screen, not the desktop.".into(),
        );
    }
    let screens = screens(&x, look.max_side, &mut notes);
    let windows = windows(&x);
    let elements = if look.windows_deep > 0 && look.max_elements > 0 {
        let front: Vec<&Window> = windows
            .iter()
            .filter(|w| !w.minimized)
            .take(look.windows_deep)
            .collect();
        match atspi::Bus::open() {
            Ok(bus) => bus.parts(&front, look.max_elements, &mut notes),
            Err(e) => {
                notes.push(format!("The parts of the windows could not be read: {e}"));
                Vec::new()
            }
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

fn screens(x: &X, max_side: u32, notes: &mut Vec<String>) -> Vec<Screen> {
    let mut list = x.monitors();
    list.sort_by_key(|(primary, r)| (!*primary, r.x, r.y));
    list.into_iter()
        .enumerate()
        .map(|(index, (primary, r))| {
            let (mut scale, mut png) = (1.0, String::new());
            if max_side > 0 {
                match shot(x, &r, max_side) {
                    Ok((s, bytes)) => {
                        scale = s;
                        png = base64::engine::general_purpose::STANDARD.encode(bytes);
                    }
                    Err(e) => notes.push(format!("Screen {index}: no picture ({e}).")),
                }
            }
            Screen {
                index,
                primary,
                rect: r,
                scale,
                png,
            }
        })
        .collect()
}

/// The picture's size for a screen: the longest side at most `max_side`, never larger than the screen.
pub fn fit(width: i32, height: i32, max_side: u32) -> (i32, i32, f64) {
    crate::screen::fit_size(width, height, max_side)
}

fn shot(x: &X, r: &Rect, max_side: u32) -> Result<(f64, Vec<u8>), String> {
    let img =
        x.c.get_image(
            ImageFormat::Z_PIXMAP,
            x.root,
            r.x as i16,
            r.y as i16,
            r.width as u16,
            r.height as u16,
            !0,
        )
        .map_err(|e| e.to_string())?
        .reply()
        .map_err(|e| e.to_string())?;
    let (w, h) = (r.width as usize, r.height as usize);
    // 24- and 32-bit screens come as 4 bytes a pixel, blue first.
    if img.data.len() < w * h * 4 {
        return Err(format!("an unusual screen format (depth {})", img.depth));
    }
    let (tw, th, scale) = fit(r.width, r.height, max_side);
    let rgb = shrink(&img.data, w, h, tw as usize, th as usize);
    Ok((scale, png(tw as u32, th as u32, &rgb)?))
}

/// Scales a BGRX picture down to tw x th by averaging each target pixel's area; gives RGB.
pub fn shrink(bgrx: &[u8], w: usize, h: usize, tw: usize, th: usize) -> Vec<u8> {
    let mut out = Vec::with_capacity(tw * th * 3);
    for ty in 0..th {
        let (y0, y1) = (ty * h / th, ((ty + 1) * h / th).max(ty * h / th + 1).min(h));
        for tx in 0..tw {
            let (x0, x1) = (tx * w / tw, ((tx + 1) * w / tw).max(tx * w / tw + 1).min(w));
            let (mut b, mut g, mut r, mut n) = (0u32, 0u32, 0u32, 0u32);
            for y in y0..y1 {
                let row = y * w * 4;
                for x in x0..x1 {
                    let i = row + x * 4;
                    b += u32::from(bgrx[i]);
                    g += u32::from(bgrx[i + 1]);
                    r += u32::from(bgrx[i + 2]);
                    n += 1;
                }
            }
            let n = n.max(1);
            out.extend([(r / n) as u8, (g / n) as u8, (b / n) as u8]);
        }
    }
    out
}

fn png(width: u32, height: u32, rgb: &[u8]) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    let mut enc = png::Encoder::new(&mut out, width, height);
    enc.set_color(png::ColorType::Rgb);
    enc.set_depth(png::BitDepth::Eight);
    enc.set_compression(png::Compression::Fast);
    let mut writer = enc.write_header().map_err(|e| e.to_string())?;
    writer.write_image_data(rgb).map_err(|e| e.to_string())?;
    drop(writer);
    Ok(out)
}

fn program(pid: u32) -> String {
    std::fs::read_to_string(format!("/proc/{pid}/comm"))
        .map(|s| s.trim().to_string())
        .unwrap_or_default()
}

/// The window manager's windows, front first: normal windows and dialogs only (no panels, docks or the desktop).
fn windows(x: &X) -> Vec<Window> {
    let active = x
        .prop32(x.root, "_NET_ACTIVE_WINDOW")
        .first()
        .copied()
        .unwrap_or(0);
    let mut ids = x.prop32(x.root, "_NET_CLIENT_LIST_STACKING");
    if ids.is_empty() {
        ids = x.prop32(x.root, "_NET_CLIENT_LIST");
    }
    ids.reverse();
    let (normal, dialog, utility) = (
        x.atom("_NET_WM_WINDOW_TYPE_NORMAL"),
        x.atom("_NET_WM_WINDOW_TYPE_DIALOG"),
        x.atom("_NET_WM_WINDOW_TYPE_UTILITY"),
    );
    let (hidden, max_v, max_h, full) = (
        x.atom("_NET_WM_STATE_HIDDEN"),
        x.atom("_NET_WM_STATE_MAXIMIZED_VERT"),
        x.atom("_NET_WM_STATE_MAXIMIZED_HORZ"),
        x.atom("_NET_WM_STATE_FULLSCREEN"),
    );
    let mut out = Vec::new();
    for id in ids {
        let types = x.prop32(id, "_NET_WM_WINDOW_TYPE");
        if !types.is_empty() && !types.iter().any(|t| [normal, dialog, utility].contains(t)) {
            continue;
        }
        let Some(rect) = x.rect(id) else { continue };
        let state = x.prop32(id, "_NET_WM_STATE");
        let pid = x.prop32(id, "_NET_WM_PID").first().copied().unwrap_or(0);
        out.push(Window {
            id: u64::from(id),
            title: x.title(id),
            app: program(pid),
            pid,
            rect,
            focused: id == active,
            minimized: state.contains(&hidden),
            maximized: (state.contains(&max_v) && state.contains(&max_h)) || state.contains(&full),
        });
    }
    // The focused window first, minimized ones last (the list is front first otherwise).
    out.sort_by_key(|w| (w.minimized, !w.focused));
    out
}

/// The windows, front first, as (owner's pid, place in pixels), for the face's "is Jagnar covered" check
/// (window_cover.rs); minimized ones are left out. None on Wayland, which does not tell an app about other windows.
pub fn front_windows() -> Option<Vec<(u32, Rect)>> {
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        return None;
    }
    let x = x().ok()?;
    Some(
        windows(&x)
            .into_iter()
            .filter(|w| !w.minimized)
            .map(|w| (w.pid, w.rect))
            .collect(),
    )
}

/// Plain words for an AT-SPI role (AtspiRole numbers), as Windows' parts are named.
pub fn role_word(role: u32) -> &'static str {
    match role {
        7 => "check box",
        8 | 35 | 45 | 59 => "menu item",
        11 | 76 => "combo box",
        2 | 16 | 23 | 28 | 69 => "window",
        26 | 27 | 100 => "image",
        29 | 73 | 83 | 116 | 101 | 81 => "text",
        31 | 98 => "list",
        32 => "list item",
        33 | 41 => "menu",
        34 => "menu bar",
        37 => "tab item",
        38 => "tab",
        39 | 49 | 53 | 68 | 75 => "pane",
        40 | 61 | 79 | 77 => "edit",
        42 | 103 => "progress bar",
        43 | 62 | 129 => "button",
        44 => "radio button",
        48 => "scroll bar",
        50 => "separator",
        51 => "slider",
        52 => "spinner",
        54 | 102 => "status bar",
        55 => "table",
        56 => "data item",
        10 | 47 | 57 | 58 => "header item",
        60 | 82 | 94 | 95 | 96 | 92 | 93 => "document",
        63 => "tool bar",
        64 => "tool tip",
        65 | 66 => "tree",
        71 | 72 | 85 | 87 | 99 | 20 | 25 | 105 | 109 | 110 | 84 => "group",
        88 => "hyperlink",
        90 => "list item",
        91 => "tree item",
        104 => "title bar",
        _ => "custom",
    }
}

/// AT-SPI state bits used here.
mod state {
    pub const CHECKED: u32 = 4;
    pub const EDITABLE: u32 = 7;
    pub const ENABLED: u32 = 8;
    pub const FOCUSED: u32 = 12;
    pub const PRESSED: u32 = 20;
    pub const SELECTED: u32 = 23;
    pub const SENSITIVE: u32 = 24;
    pub const SHOWING: u32 = 25;
    pub const INDETERMINATE: u32 = 32;

    pub fn has(set: &[u32], bit: u32) -> bool {
        set.get((bit / 32) as usize)
            .is_some_and(|w| w & (1 << (bit % 32)) != 0)
    }
}

mod atspi {
    use super::{
        CALL, Element, PARTS_TIME, Properties, Rect, Window, clip, role_word, state, worth_giving,
    };
    use dbus::blocking::Connection;
    use std::time::Instant;

    type Node = (String, dbus::Path<'static>);

    const ACC: &str = "org.a11y.atspi.Accessible";

    pub struct Bus {
        c: Connection,
    }

    impl Bus {
        /// The accessibility bus, with the desktop's accessibility turned on (browsers and Electron apps build their
        /// parts only then).
        pub fn open() -> Result<Bus, String> {
            let s = Connection::new_session().map_err(|e| e.to_string())?;
            let p = s.with_proxy("org.a11y.Bus", "/org/a11y/bus", CALL);
            if !p
                .get::<bool>("org.a11y.Status", "IsEnabled")
                .unwrap_or(false)
            {
                let _ = p.set("org.a11y.Status", "IsEnabled", true);
            }
            let (addr,): (String,) = p
                .method_call("org.a11y.Bus", "GetAddress", ())
                .map_err(|e| format!("no accessibility bus ({e})"))?;
            let mut ch = dbus::channel::Channel::open_private(&addr).map_err(|e| e.to_string())?;
            ch.register().map_err(|e| e.to_string())?;
            Ok(Bus {
                c: Connection::from(ch),
            })
        }

        fn children(&self, n: &Node) -> Vec<Node> {
            self.c
                .with_proxy(n.0.clone(), n.1.clone(), CALL)
                .method_call::<(Vec<(String, dbus::Path<'static>)>,), _, _, _>(
                    ACC,
                    "GetChildren",
                    (),
                )
                .map(|(v,)| v)
                .unwrap_or_default()
        }

        fn name(&self, n: &Node) -> String {
            self.c
                .with_proxy(n.0.clone(), n.1.clone(), CALL)
                .get::<String>(ACC, "Name")
                .unwrap_or_default()
        }

        fn role(&self, n: &Node) -> u32 {
            self.c
                .with_proxy(n.0.clone(), n.1.clone(), CALL)
                .method_call::<(u32,), _, _, _>(ACC, "GetRole", ())
                .map(|(r,)| r)
                .unwrap_or(0)
        }

        fn states(&self, n: &Node) -> Vec<u32> {
            self.c
                .with_proxy(n.0.clone(), n.1.clone(), CALL)
                .method_call::<(Vec<u32>,), _, _, _>(ACC, "GetState", ())
                .map(|(s,)| s)
                .unwrap_or_default()
        }

        /// A part's place: on the screen (0), or within its window (1).
        fn extents(&self, n: &Node) -> Option<Rect> {
            self.extents_in(n, 0)
        }

        fn extents_in(&self, n: &Node, kind: u32) -> Option<Rect> {
            self.c
                .with_proxy(n.0.clone(), n.1.clone(), CALL)
                .method_call::<((i32, i32, i32, i32),), _, _, _>(
                    "org.a11y.atspi.Component",
                    "GetExtents",
                    (kind,),
                )
                .ok()
                .map(|((x, y, width, height),)| Rect {
                    x,
                    y,
                    width,
                    height,
                })
        }

        fn text(&self, n: &Node) -> String {
            self.c
                .with_proxy(n.0.clone(), n.1.clone(), CALL)
                .method_call::<(String,), _, _, _>(
                    "org.a11y.atspi.Text",
                    "GetText",
                    (0i32, 2000i32),
                )
                .map(|(t,)| t)
                .unwrap_or_default()
        }

        fn number(&self, n: &Node) -> Option<f64> {
            self.c
                .with_proxy(n.0.clone(), n.1.clone(), CALL)
                .get::<f64>("org.a11y.atspi.Value", "CurrentValue")
                .ok()
        }

        fn pid(&self, app: &str) -> u32 {
            self.c
                .with_proxy("org.freedesktop.DBus", "/org/freedesktop/DBus", CALL)
                .method_call::<(u32,), _, _, _>(
                    "org.freedesktop.DBus",
                    "GetConnectionUnixProcessID",
                    (app,),
                )
                .map(|(p,)| p)
                .unwrap_or(0)
        }

        /// The top-level AT-SPI frame of each front window: the app with the window's process and a frame of the
        /// window's title (or the nearest place); apps in a sandbox (other process numbers) by the title alone.
        fn frame_of(&self, apps: &[(Node, u32)], w: &Window) -> Option<Node> {
            let near = |r: &Rect| {
                (r.x - w.rect.x).abs()
                    + (r.y - w.rect.y).abs()
                    + (r.width - w.rect.width).abs()
                    + (r.height - w.rect.height).abs()
            };
            let mut best: Option<(i32, Node)> = None;
            let mine: Vec<&(Node, u32)> = apps.iter().filter(|(_, p)| *p == w.pid).collect();
            let pool: Vec<&(Node, u32)> = if mine.is_empty() {
                apps.iter().collect()
            } else {
                mine.clone()
            };
            for (app, _) in pool {
                for f in self.children(app) {
                    let name = self.name(&f);
                    let score = if !w.title.is_empty() && name == w.title {
                        0
                    } else if mine.is_empty() {
                        continue;
                    } else {
                        1 + self.extents(&f).map(|r| near(&r)).unwrap_or(100_000)
                    };
                    if best.as_ref().is_none_or(|(s, _)| score < *s) {
                        best = Some((score, f));
                    }
                }
            }
            best.map(|(_, f)| f)
        }

        pub fn parts(
            &self,
            front: &[&Window],
            max: usize,
            notes: &mut Vec<String>,
        ) -> Vec<Element> {
            let root: Node = (
                "org.a11y.atspi.Registry".into(),
                dbus::Path::from("/org/a11y/atspi/accessible/root"),
            );
            let apps: Vec<(Node, u32)> = self
                .children(&root)
                .into_iter()
                .map(|a| {
                    let pid = self.pid(&a.0);
                    (a, pid)
                })
                .collect();
            let until = Instant::now() + PARTS_TIME;
            let mut out = Vec::new();
            for w in front {
                let Some(frame) = self.frame_of(&apps, w) else {
                    notes.push(format!(
                        "\"{}\" gives no parts (it may not support accessibility; the picture shows it).",
                        w.title
                    ));
                    continue;
                };
                let start = out.len();
                // GTK 4 gives no places on the screen (all say 0,0), only within the window: those are taken from the
                // window's corner.
                let shift = match self.extents(&frame) {
                    Some(f) if f.x == 0 && f.y == 0 && (w.rect.x, w.rect.y) != (0, 0) => {
                        Some((w.rect.x, w.rect.y))
                    }
                    _ => None,
                };
                self.walk(&frame, (w.id, shift), 0, &mut out, max, until);
                if out.len() - start < 12
                    && matches!(
                        w.app.as_str(),
                        "chrome"
                            | "chromium"
                            | "vivaldi-bin"
                            | "brave"
                            | "code"
                            | "electron"
                            | "msedge"
                    )
                {
                    notes.push(format!(
                        "\"{}\" shows few parts: a browser or app started before accessibility was on builds them \
                         after it is restarted.",
                        w.title
                    ));
                }
                if out.len() >= max {
                    notes.push(format!("Only the first {max} parts are given."));
                    break;
                }
                if Instant::now() >= until {
                    notes.push(
                        "A window took too long to answer; some of its parts are left out.".into(),
                    );
                    break;
                }
            }
            out.truncate(max);
            out
        }

        fn walk(
            &self,
            n: &Node,
            // The window (its id) and, for GTK 4, its corner on the screen: places are then taken within the window.
            (window, shift): (u64, Option<(i32, i32)>),
            depth: usize,
            out: &mut Vec<Element>,
            max: usize,
            until: Instant,
        ) {
            if depth > 60 || out.len() >= max || Instant::now() >= until {
                return;
            }
            let st = self.states(n);
            // No states at all (a web view's plug and socket) is unknown, not hidden. A part not showing is left
            // out, but its own parts are still read: a web view's frame says neither showing nor visible.
            let known = st.iter().any(|w| *w != 0);
            let showing = !known || state::has(&st, state::SHOWING);
            let role = self.role(n);
            let word = role_word(role);
            let password = role == 40;
            let editable = state::has(&st, state::EDITABLE);
            let word = if word == "edit" && !editable && role == 61 {
                "text"
            } else {
                word
            };
            let mut name = self.name(n);
            let mut value = String::new();
            let mut on = None;
            match word {
                "text" if name.trim().is_empty() => name = self.text(n),
                "edit" | "combo box" if !password => value = self.text(n),
                "slider" | "spinner" | "progress bar" => {
                    if let Some(v) = self.number(n) {
                        value = if v.fract() == 0.0 {
                            format!("{v:.0}")
                        } else {
                            format!("{v:.2}")
                        };
                    }
                }
                "check box" | "radio button" => {
                    on = Some(if state::has(&st, state::INDETERMINATE) {
                        "mixed"
                    } else if state::has(&st, state::CHECKED) {
                        "on"
                    } else {
                        "off"
                    });
                }
                "tab item" => {
                    on = Some(if state::has(&st, state::SELECTED) {
                        "on"
                    } else {
                        "off"
                    })
                }
                "button" if role == 62 => {
                    on = Some(
                        if state::has(&st, state::PRESSED) || state::has(&st, state::CHECKED) {
                            "on"
                        } else {
                            "off"
                        },
                    )
                }
                "menu item" if role == 8 || role == 45 => {
                    on = Some(if state::has(&st, state::CHECKED) {
                        "on"
                    } else {
                        "off"
                    })
                }
                _ => {}
            }
            let got = match shift {
                Some((sx, sy)) => self.extents_in(n, 1).map(|r| Rect {
                    x: r.x + sx,
                    y: r.y + sy,
                    ..r
                }),
                None => self.extents(n),
            };
            let r = got.unwrap_or(Rect {
                x: 0,
                y: 0,
                width: 0,
                height: 0,
            });
            let (name, value) = (clip(&name), clip(&value));
            if depth > 0 && showing && worth_giving(word, &name, &value, &r) {
                out.push(Element {
                    window,
                    role: word.to_string(),
                    name,
                    value,
                    state: on.map(str::to_string),
                    rect: r,
                    enabled: !known
                        || state::has(&st, state::SENSITIVE)
                        || state::has(&st, state::ENABLED),
                    focused: state::has(&st, state::FOCUSED),
                    password,
                });
            }
            // A text's parts are its own words; a field's are its lines.
            if word == "text" || word == "edit" {
                return;
            }
            for c in self.children(n) {
                self.walk(&c, (window, shift), depth + 1, out, max, until);
                if out.len() >= max || Instant::now() >= until {
                    return;
                }
            }
        }
    }
}

// ---- V2 Act ----

/// Where Jagnar's last act left the pointer, and when. Older than this, it no longer counts.
static LAST: Mutex<Option<((i32, i32), Instant)>> = Mutex::new(None);
const LAST_COUNTS: Duration = Duration::from_secs(120);

fn guard(x: &X) -> Result<(), String> {
    let mut last = LAST.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((p, at)) = *last
        && at.elapsed() < LAST_COUNTS
    {
        let now = x.pointer();
        if crate::screen_act::moved_away((p.0 as f64, p.1 as f64), (now.0 as f64, now.1 as f64)) {
            *last = None;
            return Err(format!("{STOPPED}, so Jagnar left it to you."));
        }
    }
    Ok(())
}

fn remember(x: &X) {
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = Some((x.pointer(), Instant::now()));
    keep_awake(Duration::from_secs(5 * 60));
}

/// Forgets where Jagnar's last act left the pointer: the user's Allow for an asked act moved it to press Allow.
pub fn forget() {
    *LAST.lock().unwrap_or_else(|e| e.into_inner()) = None;
}

static AWAKE_UNTIL: Mutex<Option<Instant>> = Mutex::new(None);

/// Keeps the screen from blanking and locking itself until `for_` from now: the desktop's own inhibitor
/// (gnome-session-inhibit, else systemd-inhibit) holding a `sleep` that ends by itself.
pub fn keep_awake(for_: Duration) {
    let until = Instant::now() + for_;
    let mut awake = AWAKE_UNTIL.lock().unwrap_or_else(|e| e.into_inner());
    if awake.is_some_and(|u| u >= until) {
        return;
    }
    *awake = Some(until + Duration::from_secs(60));
    let secs = (for_.as_secs() + 60).to_string();
    let quiet = |c: &mut std::process::Command| {
        c.stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
    };
    let started = quiet(std::process::Command::new("gnome-session-inhibit").args([
        "--inhibit",
        "idle",
        "--reason",
        "Jagnar is using the screen",
        "sleep",
        &secs,
    ]))
    .or_else(|_| {
        quiet(std::process::Command::new("systemd-inhibit").args([
            "--what=idle",
            "--who=Jagnar",
            "--why=Jagnar is using the screen",
            "sleep",
            &secs,
        ]))
    });
    if let Ok(mut c) = started {
        std::thread::spawn(move || {
            let _ = c.wait();
        });
    }
}

fn on_screen(x: &X, px: i32, py: i32) -> Result<(), String> {
    if x.monitors()
        .iter()
        .any(|(_, r)| px >= r.x && py >= r.y && px < r.x + r.width && py < r.y + r.height)
    {
        return Ok(());
    }
    Err(format!(
        "{px},{py} is outside every screen, so there is nothing there to use: the place was worked out wrong. Look \
         again and take the place from the new look."
    ))
}

fn pause(ms: u64) {
    std::thread::sleep(Duration::from_millis(ms));
}

fn fake(x: &X, kind: u8, detail: u8, px: i32, py: i32) -> Result<(), String> {
    x.c.xtest_fake_input(kind, detail, 0, x.root, px as i16, py as i16, 0)
        .map_err(|e| format!("The screen did not take it: {e}"))?;
    Ok(())
}

fn point_to(x: &X, px: i32, py: i32) -> Result<(), String> {
    on_screen(x, px, py)?;
    fake(x, MOTION_NOTIFY_EVENT, 0, px, py)?;
    x.sync();
    Ok(())
}

fn button_no(b: Button) -> u8 {
    match b {
        Button::Left => 1,
        Button::Middle => 2,
        Button::Right => 3,
    }
}

pub fn act(a: &Act) -> Result<Value, String> {
    let x = x()?;
    if !matches!(a, Act::Cursor | Act::Window { .. } | Act::Awake { .. }) {
        if locked() {
            return Err(LOCKED.into());
        }
        guard(&x)?;
    }
    let done = match a {
        Act::Cursor => {
            let (px, py) = x.pointer();
            return Ok(json!({"x": px, "y": py}));
        }
        Act::Awake { minutes } => {
            let minutes = (*minutes).clamp(1, 240);
            keep_awake(Duration::from_secs(u64::from(minutes) * 60));
            return Ok(json!({"done": format!("The screen stays on for {minutes} minutes.")}));
        }
        Act::Move { x: px, y: py } => {
            point_to(&x, *px, *py)?;
            format!("Moved the pointer to {px},{py}.")
        }
        Act::Click {
            x: px,
            y: py,
            button,
            count,
        } => {
            point_to(&x, *px, *py)?;
            pause(30);
            let b = button_no(*button);
            for i in 0..(*count).clamp(1, 3) {
                if i > 0 {
                    pause(40);
                }
                fake(&x, BUTTON_PRESS_EVENT, b, 0, 0)?;
                fake(&x, BUTTON_RELEASE_EVENT, b, 0, 0)?;
                x.sync();
            }
            let what = match (button, count) {
                (Button::Right, _) => "Right-clicked",
                (Button::Middle, _) => "Middle-clicked",
                (_, 2) => "Double-clicked",
                (_, 3) => "Triple-clicked",
                _ => "Clicked",
            };
            format!("{what} at {px},{py}.")
        }
        Act::Drag {
            x: px,
            y: py,
            to_x,
            to_y,
            button,
        } => {
            on_screen(&x, *to_x, *to_y)?;
            point_to(&x, *px, *py)?;
            pause(30);
            let b = button_no(*button);
            fake(&x, BUTTON_PRESS_EVENT, b, 0, 0)?;
            x.sync();
            const STEPS: i32 = 12;
            for i in 1..=STEPS {
                pause(15);
                fake(
                    &x,
                    MOTION_NOTIFY_EVENT,
                    0,
                    px + (to_x - px) * i / STEPS,
                    py + (to_y - py) * i / STEPS,
                )?;
                x.sync();
            }
            pause(30);
            fake(&x, BUTTON_RELEASE_EVENT, b, 0, 0)?;
            x.sync();
            format!("Dragged from {px},{py} to {to_x},{to_y}.")
        }
        Act::Scroll {
            x: px,
            y: py,
            dx,
            dy,
        } => {
            point_to(&x, *px, *py)?;
            // Wheel buttons: 4 up, 5 down, 6 left, 7 right; one press per notch.
            for (n, less, more) in [(*dy, 4u8, 5u8), (*dx, 6, 7)] {
                let b = if n < 0 { less } else { more };
                for _ in 0..n.unsigned_abs().min(50) {
                    fake(&x, BUTTON_PRESS_EVENT, b, 0, 0)?;
                    fake(&x, BUTTON_RELEASE_EVENT, b, 0, 0)?;
                }
            }
            x.sync();
            format!("Scrolled at {px},{py}.")
        }
        Act::Type { text } => {
            let mut k = Keys::new(&x)?;
            for c in text.chars() {
                match c {
                    '\r' => continue,
                    '\n' => k.tap(0xff0d, &[])?,
                    '\t' => k.tap(0xff09, &[])?,
                    c => k.tap(keysym_of(c), &[])?,
                }
                pause(3);
            }
            k.done();
            format!("Typed {} characters.", text.chars().count())
        }
        Act::Keys { keys } => {
            let chords = parse_keys(keys)?;
            let mut k = Keys::new(&x)?;
            for (i, c) in chords.iter().enumerate() {
                if i > 0 {
                    pause(60);
                }
                k.chord(c)?;
            }
            k.done();
            format!("Pressed {keys}.")
        }
        Act::Window {
            id,
            action,
            x: wx,
            y: wy,
            width,
            height,
        } => {
            return window(&x, *id as u32, action, *wx, *wy, *width, *height)
                .map(|d| json!({"done": d}));
        }
        Act::Open { .. } => unreachable!("opened in screen_act::act"),
    };
    pause(50);
    remember(&x);
    Ok(json!({"done": done}))
}

// ---- Keys ----

const SHIFT_L: u32 = 0xffe1;

/// The X keysym of a character: Latin-1 as it is, any other character by its Unicode number.
pub fn keysym_of(c: char) -> u32 {
    let n = c as u32;
    if (0x20..=0x7e).contains(&n) || (0xa0..=0xff).contains(&n) {
        n
    } else {
        0x0100_0000 | n
    }
}

/// A Windows virtual key (as `parse_keys` gives it) as an X keysym.
pub fn keysym_of_vk(vk: u16) -> Option<u32> {
    Some(match vk {
        0x41..=0x5A => u32::from(vk) + 0x20,
        0x30..=0x39 => u32::from(vk),
        0x70..=0x87 => 0xffbe + u32::from(vk - 0x70),
        0x0D => 0xff0d,
        0x09 => 0xff09,
        0x1B => 0xff1b,
        0x20 => 0x20,
        0x08 => 0xff08,
        0x2E => 0xffff,
        0x2D => 0xff63,
        0x24 => 0xff50,
        0x23 => 0xff57,
        0x21 => 0xff55,
        0x22 => 0xff56,
        0x25 => 0xff51,
        0x26 => 0xff52,
        0x27 => 0xff53,
        0x28 => 0xff54,
        0x14 => 0xffe5,
        0x2C => 0xff61,
        0x5D => 0xff67,
        0xBB => 0x3d,
        0xBD => 0x2d,
        0xAF => 0x1008ff13,
        0xAE => 0x1008ff11,
        0xAD => 0x1008ff12,
        0xB3 => 0x1008ff14,
        0xB0 => 0x1008ff17,
        0xB1 => 0x1008ff16,
        0x11 => 0xffe3,
        0x10 => SHIFT_L,
        0x12 => 0xffe9,
        0x5B => 0xffeb,
        _ => return None,
    })
}

/// The keyboard's map, and spare keys lent to characters the keyboard has no key for (given back when done).
struct Keys<'a> {
    x: &'a X,
    min: u8,
    per: usize,
    map: Vec<u32>,
    /// Keys with no symbols, lent in turn: a key is mapped anew only after the others, so a program still reading
    /// the last character never sees the next one's symbol on its key.
    free: Vec<u8>,
    /// Lent keys and the symbol each holds now.
    lent: Vec<(u8, u32)>,
    turn: usize,
}

impl<'a> Keys<'a> {
    fn new(x: &'a X) -> Result<Keys<'a>, String> {
        let (min, max) = (x.c.setup().min_keycode, x.c.setup().max_keycode);
        let m =
            x.c.get_keyboard_mapping(min, max - min + 1)
                .map_err(|e| e.to_string())?
                .reply()
                .map_err(|e| e.to_string())?;
        Ok(Keys {
            x,
            min,
            per: usize::from(m.keysyms_per_keycode),
            map: m.keysyms,
            free: Vec::new(),
            lent: Vec::new(),
            turn: 0,
        })
    }

    /// The key and whether Shift gives the keysym there.
    fn find(&self, sym: u32) -> Option<(u8, bool)> {
        let n = self.map.len() / self.per.max(1);
        for level in 0..2.min(self.per) {
            for k in 0..n {
                if self.map[k * self.per + level] == sym {
                    return Some((self.min + k as u8, level == 1));
                }
            }
        }
        None
    }

    /// A key with no symbols at all, borrowed for a character missing from the keyboard.
    fn lend(&mut self, sym: u32) -> Result<u8, String> {
        if let Some((k, _)) = self.lent.iter().find(|(_, s)| *s == sym) {
            return Ok(*k);
        }
        if self.free.is_empty() {
            let n = self.map.len() / self.per.max(1);
            self.free = (0..n)
                .rev()
                .filter(|k| {
                    self.map[k * self.per..(k + 1) * self.per]
                        .iter()
                        .all(|s| *s == 0)
                })
                .take(8)
                .map(|k| self.min + k as u8)
                .collect();
            if self.free.is_empty() {
                return Err("The keyboard has no free key to type that character with.".into());
            }
        }
        let key = self.free[self.turn % self.free.len()];
        self.turn += 1;
        self.lent.retain(|(k, _)| *k != key);
        self.lent.push((key, sym));
        let syms = vec![sym; self.per];
        self.x
            .c
            .change_keyboard_mapping(1, key, self.per as u8, &syms)
            .map_err(|e| e.to_string())?;
        self.x.sync();
        // Programs read the new map when told of the change.
        pause(30);
        Ok(key)
    }

    fn press(&self, key: u8, down: bool) -> Result<(), String> {
        fake(
            self.x,
            if down {
                KEY_PRESS_EVENT
            } else {
                KEY_RELEASE_EVENT
            },
            key,
            0,
            0,
        )
    }

    fn tap(&mut self, sym: u32, held: &[u8]) -> Result<(), String> {
        let (key, shift) = match self.find(sym) {
            Some(k) => k,
            None => (self.lend(sym)?, false),
        };
        let shift_key = if shift
            && !held
                .iter()
                .any(|h| self.find(SHIFT_L).map(|s| s.0) == Some(*h))
        {
            self.find(SHIFT_L).map(|s| s.0)
        } else {
            None
        };
        if let Some(s) = shift_key {
            self.press(s, true)?;
        }
        self.press(key, true)?;
        self.press(key, false)?;
        if let Some(s) = shift_key {
            self.press(s, false)?;
        }
        self.x.sync();
        Ok(())
    }

    fn chord(&mut self, c: &Chord) -> Result<(), String> {
        let mut held = Vec::new();
        for m in &c.mods {
            let sym = keysym_of_vk(*m).ok_or("A held key has no key here.")?;
            let (k, _) = self
                .find(sym)
                .ok_or("A held key is not on this keyboard.")?;
            held.push(k);
        }
        let sym = match c.key {
            Key::Vk(vk) => keysym_of_vk(vk).ok_or("That key is not on this keyboard.")?,
            Key::Char(ch) => keysym_of(ch),
        };
        for k in &held {
            self.press(*k, true)?;
        }
        let is_mod = self.find(sym).is_some_and(|(k, _)| held.contains(&k));
        let r = if is_mod { Ok(()) } else { self.tap(sym, &held) };
        for k in held.iter().rev() {
            self.press(*k, false)?;
        }
        self.x.sync();
        r
    }

    /// Gives the borrowed keys back.
    fn done(&mut self) {
        if self.lent.is_empty() {
            return;
        }
        // The program reads the last borrowed key before it goes.
        pause(150);
        let zeros = vec![0u32; self.per];
        for (k, _) in self.lent.drain(..) {
            let _ = self
                .x
                .c
                .change_keyboard_mapping(1, k, self.per as u8, &zeros);
        }
        self.x.sync();
    }
}

// ---- Windows ----

fn window(
    x: &X,
    id: u32,
    action: &str,
    wx: Option<i32>,
    wy: Option<i32>,
    width: Option<i32>,
    height: Option<i32>,
) -> Result<String, String> {
    if x.rect(id).is_none() {
        return Err("That window is not open any more.".into());
    }
    let title = {
        let t = x.title(id);
        if t.is_empty() {
            "the window".to_string()
        } else {
            t
        }
    };
    const PAGER: u32 = 2;
    let (max_v, max_h, full) = (
        x.atom("_NET_WM_STATE_MAXIMIZED_VERT"),
        x.atom("_NET_WM_STATE_MAXIMIZED_HORZ"),
        x.atom("_NET_WM_STATE_FULLSCREEN"),
    );
    match action {
        "focus" => {
            x.message(id, "_NET_ACTIVE_WINDOW", [PAGER, 0, 0, 0, 0])?;
            pause(150);
            if x.prop32(x.root, "_NET_ACTIVE_WINDOW").first() != Some(&id) {
                return Err(format!("The desktop kept \"{title}\" behind."));
            }
            Ok(format!("\"{title}\" is in front."))
        }
        "minimize" => {
            // WM_CHANGE_STATE to IconicState (3).
            x.message(id, "WM_CHANGE_STATE", [3, 0, 0, 0, 0])?;
            Ok(format!("Minimized \"{title}\"."))
        }
        "maximize" => {
            x.message(id, "_NET_WM_STATE", [1, max_v, max_h, PAGER, 0])?;
            Ok(format!("Maximized \"{title}\"."))
        }
        "restore" => {
            x.message(id, "_NET_WM_STATE", [0, max_v, max_h, PAGER, 0])?;
            x.message(id, "_NET_WM_STATE", [0, full, 0, PAGER, 0])?;
            x.message(id, "_NET_ACTIVE_WINDOW", [PAGER, 0, 0, 0, 0])?;
            Ok(format!("Restored \"{title}\"."))
        }
        "move" => {
            let (Some(mx), Some(my)) = (wx, wy) else {
                return Err("Moving a window needs x and y.".into());
            };
            x.message(id, "_NET_WM_STATE", [0, max_v, max_h, PAGER, 0])?;
            let mut flags = (1 << 8) | (1 << 9) | (PAGER << 12);
            if width.is_some() && height.is_some() {
                flags |= (1 << 10) | (1 << 11);
            }
            x.message(
                id,
                "_NET_MOVERESIZE_WINDOW",
                [
                    flags,
                    mx as u32,
                    my as u32,
                    width.unwrap_or(0) as u32,
                    height.unwrap_or(0) as u32,
                ],
            )?;
            Ok(format!("Moved \"{title}\" to {mx},{my}."))
        }
        "close" => {
            x.message(id, "_NET_CLOSE_WINDOW", [0, PAGER, 0, 0, 0])?;
            Ok(format!("Asked \"{title}\" to close."))
        }
        "hide" | "show" => {
            let pid = x.prop32(id, "_NET_WM_PID").first().copied().unwrap_or(0);
            if !program(pid).to_lowercase().starts_with("jagnar") {
                return Err("Only Jagnar's own windows are hidden or shown this way.".into());
            }
            if action == "hide" {
                x.message(id, "WM_CHANGE_STATE", [3, 0, 0, 0, 0])?;
            } else {
                x.message(id, "_NET_ACTIVE_WINDOW", [PAGER, 0, 0, 0, 0])?;
            }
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn characters_and_keys_become_keysyms() {
        assert_eq!(keysym_of('a'), 0x61);
        assert_eq!(keysym_of('é'), 0xe9);
        assert_eq!(keysym_of('অ'), 0x0100_0985);
        assert_eq!(keysym_of_vk(0x4C), Some(0x6c));
        assert_eq!(keysym_of_vk(0x0D), Some(0xff0d));
        assert_eq!(keysym_of_vk(0x70), Some(0xffbe));
        assert_eq!(keysym_of_vk(0x7B), Some(0xffc9));
        assert_eq!(keysym_of_vk(0x5B), Some(0xffeb));
    }

    #[test]
    fn roles_read_as_on_windows() {
        assert_eq!(role_word(43), "button");
        assert_eq!(role_word(79), "edit");
        assert_eq!(role_word(88), "hyperlink");
        assert_eq!(role_word(37), "tab item");
        assert_eq!(role_word(7), "check box");
        assert_eq!(role_word(95), "document");
        assert_eq!(role_word(1000), "custom");
    }

    #[test]
    fn state_bits_read_across_both_words() {
        let set = [1 << state::FOCUSED | 1 << state::SHOWING, 1];
        assert!(state::has(&set, state::FOCUSED));
        assert!(state::has(&set, state::SHOWING));
        assert!(state::has(&set, state::INDETERMINATE));
        assert!(!state::has(&set, state::CHECKED));
    }

    #[test]
    fn pictures_shrink_by_area() {
        // 2x2 BGRX: white, black / black, white -> one grey pixel.
        let px = [255, 255, 255, 0, 0, 0, 0, 0, 0, 0, 0, 0, 255, 255, 255, 0];
        assert_eq!(shrink(&px, 2, 2, 1, 1), vec![127, 127, 127]);
        assert_eq!(fit(1920, 1080, 1568), (1568, 882, 1568.0 / 1920.0));
        assert_eq!(fit(800, 600, 1568).2, 1.0);
    }

    /// By hand on a Linux desktop (X11): cargo test --lib screen_linux::tests::live -- --ignored --nocapture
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
                "window {} [{}] {:?} focused={} min={} max={} {:?}",
                w.id, w.app, w.title, w.focused, w.minimized, w.maximized, w.rect
            );
        }
        for e in s.elements.iter().take(80) {
            eprintln!(
                "  {} {:?} = {:?} {:?} {:?}",
                e.role, e.name, e.value, e.state, e.rect
            );
        }
        eprintln!("{} parts; notes: {:?}", s.elements.len(), s.notes);
        if let Some(sc) = s.screens.first()
            && !sc.png.is_empty()
        {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(&sc.png)
                .unwrap();
            std::fs::write(std::env::temp_dir().join("jagnar-linux-look.png"), bytes).unwrap();
        }
        eprintln!("cursor {}", act(&Act::Cursor).expect("cursor"));
        assert!(!s.screens.is_empty());
    }
}
