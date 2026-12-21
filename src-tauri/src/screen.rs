//! Stage V, V1 See: what is on this computer's screen, for the voice's look-act-look loop (docs/PLAN-TASKS.md, "OWNER
//! DECISION (2026-12-04)"). One look gives:
//! - a picture of each screen, scaled down so a model can read it (`scale` maps its pixels back to the screen's);
//! - the open windows, front first (title, program, place, focused, minimized);
//! - the parts of the front windows a person could read or use (buttons, fields, links, text, list items ...) with
//!   their names, values and places on the screen, from the system's accessibility tree.
//!
//! A password field's value is never read. All places are real screen pixels (the whole desktop's coordinates, which
//! can be negative for a screen left of or above the main one).
//!
//! Windows: GDI for the pictures, UI Automation for the parts. macOS: screencapture and Accessibility (AX), in
//! screen_mac.rs. Linux (X11): the X server's image and AT-SPI, in screen_linux.rs.

use serde::{Deserialize, Serialize};

/// What a look asks for.
#[derive(Debug, Clone, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct Look {
    /// The longest side of each screen's picture in pixels (0 = no pictures).
    pub max_side: u32,
    /// Read the parts of this many front windows (0 = none).
    pub windows_deep: usize,
    /// At most this many parts in all.
    pub max_elements: usize,
}

/// The longest side of a "full" picture in pixels (about 1,800-2,000 tokens a screen).
pub const PICTURE_FULL_SIDE: u32 = 1568;
/// The longest side of a "glance" picture in pixels (width x height / 750 tokens: about 600 for a wide screen).
pub const PICTURE_GLANCE_SIDE: u32 = 900;

/// How big a look's pictures are: tokens follow pixels, so a look asks only for what the job needs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum PictureSize {
    /// No picture, the text only.
    None,
    /// Small, enough to see layout, colour and what is open.
    #[default]
    Glance,
    /// As large as a model reads well.
    Full,
}

impl PictureSize {
    /// The tool's `picture` input ("none", "glance", "full"); anything else (or nothing) is the default, a glance.
    pub fn from_arg(v: &serde_json::Value) -> Self {
        match v.get("picture").and_then(|p| p.as_str()) {
            Some("none") => Self::None,
            Some("full") => Self::Full,
            _ => Self::Glance,
        }
    }

    /// The longest side of each screen's picture (0 = no pictures).
    pub fn max_side(self) -> u32 {
        match self {
            Self::None => 0,
            Self::Glance => PICTURE_GLANCE_SIDE,
            Self::Full => PICTURE_FULL_SIDE,
        }
    }
}

/// The picture's size for a screen: the longest side at most `max_side`, never larger than the screen. Returns
/// (width, height, scale).
pub fn fit_size(width: i32, height: i32, max_side: u32) -> (i32, i32, f64) {
    let long = width.max(height).max(1) as f64;
    let scale = (f64::from(max_side) / long).min(1.0);
    (
        ((f64::from(width) * scale).round() as i32).max(1),
        ((f64::from(height) * scale).round() as i32).max(1),
        scale,
    )
}

/// The margin kept around a part when a look is aimed at it, in screen pixels (so its neighbours and label show).
pub const CROP_MARGIN: i32 = 40;
/// The longest side asked of the platform for the picture a crop is cut from (never upscaled: the screen's own size).
pub const CROP_SOURCE_SIDE: u32 = 16384;

/// What a look is aimed at, when it is not all screens.
#[derive(Debug, Clone, PartialEq)]
pub enum Target {
    /// The window whose title has this piece in it.
    Window(String),
    /// A part by its number in the last look.
    Part(usize),
    /// A part by (a piece of) its name.
    PartNamed(String),
    /// A rectangle in a screen's picture of the last look (real pixels when there was none).
    Region { screen: usize, rect: Rect },
    /// One whole screen.
    Screen(usize),
}

impl Target {
    /// The tool's `target` input; `Ok(None)` when there is none (all screens).
    pub fn from_arg(v: &serde_json::Value) -> Result<Option<Self>, String> {
        let t = match v.get("target") {
            None | Some(serde_json::Value::Null) => return Ok(None),
            Some(t) => t,
        };
        let bad = || {
            "The target is one of {\"window\": \"title piece\"}, {\"part\": number or \"name\"}, {\"region\": {\"screen\", \"x\", \"y\", \"width\", \"height\"}} or {\"screen\": number}."
                .to_string()
        };
        if let Some(w) = t.get("window").and_then(|w| w.as_str()) {
            return Ok(Some(Self::Window(w.to_string())));
        }
        match t.get("part") {
            Some(p) if p.is_u64() => return Ok(Some(Self::Part(p.as_u64().unwrap_or(0) as usize))),
            Some(p) if p.is_string() => {
                return Ok(Some(Self::PartNamed(p.as_str().unwrap_or("").to_string())));
            }
            _ => {}
        }
        if let Some(r) = t.get("region") {
            let n = |k: &str| r.get(k).and_then(|x| x.as_f64());
            return match (n("x"), n("y"), n("width"), n("height")) {
                (Some(x), Some(y), Some(w), Some(h)) if w > 0.0 && h > 0.0 => {
                    Ok(Some(Self::Region {
                        screen: n("screen").unwrap_or(0.0).max(0.0) as usize,
                        rect: Rect {
                            x: x.round() as i32,
                            y: y.round() as i32,
                            width: w.round() as i32,
                            height: h.round() as i32,
                        },
                    }))
                }
                _ => Err(bad()),
            };
        }
        if let Some(n) = t.get("screen").and_then(|n| n.as_u64()) {
            return Ok(Some(Self::Screen(n as usize)));
        }
        Err(bad())
    }
}

/// The overlap of two rectangles, if they share any area.
pub fn overlap(a: &Rect, b: &Rect) -> Option<Rect> {
    let (x0, y0) = (a.x.max(b.x), a.y.max(b.y));
    let x1 = (a.x + a.width).min(b.x + b.width);
    let y1 = (a.y + a.height).min(b.y + b.height);
    (x1 > x0 && y1 > y0).then(|| Rect {
        x: x0,
        y: y0,
        width: x1 - x0,
        height: y1 - y0,
    })
}

/// The screen a rectangle is mostly on (the largest overlap).
pub fn screen_of<'a>(screens: &'a [Screen], r: &Rect) -> Option<&'a Screen> {
    screens
        .iter()
        .filter_map(|s| overlap(&s.rect, r).map(|o| (s, i64::from(o.width) * i64::from(o.height))))
        .max_by_key(|(_, area)| *area)
        .map(|(s, _)| s)
}

/// A part's box with `CROP_MARGIN` around it, cut at the screen's edges.
pub fn part_box(part: &Rect, screen: &Rect) -> Option<Rect> {
    overlap(
        &Rect {
            x: part.x - CROP_MARGIN,
            y: part.y - CROP_MARGIN,
            width: part.width + 2 * CROP_MARGIN,
            height: part.height + 2 * CROP_MARGIN,
        },
        screen,
    )
}

/// The screen and real-pixel box a target means, and a few words saying what it is. `fresh` is the look just taken
/// (windows, parts, screens); `last` is the look before it, whose numbers and pictures a part number or a region
/// refers to.
pub fn crop_box(
    fresh: &Seen,
    last: Option<&Seen>,
    target: &Target,
) -> Result<(usize, Rect, String), String> {
    match target {
        Target::Window(piece) => {
            let piece = piece.trim().to_lowercase();
            let w = fresh
                .windows
                .iter()
                .filter(|w| !piece.is_empty() && w.title.to_lowercase().contains(&piece))
                .min_by_key(|w| w.minimized)
                .ok_or_else(|| format!("No open window has \"{}\" in its title.", piece))?;
            let s = screen_of(&fresh.screens, &w.rect)
                .ok_or_else(|| format!("The window \"{}\" is not on any screen.", w.title))?;
            let b = overlap(&s.rect, &w.rect).unwrap_or_else(|| s.rect.clone());
            Ok((
                s.index,
                b,
                format!("window \"{}\" on screen {}", w.title, s.index),
            ))
        }
        Target::Part(n) => {
            let list = last.map(|l| &l.elements).unwrap_or(&fresh.elements);
            let e = list
                .get(*n)
                .ok_or_else(|| format!("There is no part {n} in the last look; look again."))?;
            part_target(fresh, e, &format!("part {n}"))
        }
        Target::PartNamed(name) => {
            let q = name.trim().to_lowercase();
            let (i, e) = fresh
                .elements
                .iter()
                .enumerate()
                .find(|(_, e)| !q.is_empty() && e.name.to_lowercase().contains(&q))
                .ok_or_else(|| format!("No part of the front window has \"{q}\" in its name."))?;
            part_target(fresh, e, &format!("part {i}"))
        }
        Target::Region { screen, rect } => {
            let s = fresh
                .screens
                .iter()
                .find(|s| s.index == *screen)
                .ok_or_else(|| format!("There is no screen {screen}; look again."))?;
            // The place is in the picture of the last look of this screen (its offset and scale), else real pixels.
            let basis = last
                .and_then(|l| l.screens.iter().find(|b| b.index == *screen))
                .unwrap_or(s);
            let sc = if basis.scale > 0.0 { basis.scale } else { 1.0 };
            let real = Rect {
                x: basis.rect.x + (f64::from(rect.x) / sc).round() as i32,
                y: basis.rect.y + (f64::from(rect.y) / sc).round() as i32,
                width: (f64::from(rect.width) / sc).round() as i32,
                height: (f64::from(rect.height) / sc).round() as i32,
            };
            let b = overlap(&s.rect, &real)
                .ok_or_else(|| format!("The region is outside screen {screen}; look again."))?;
            Ok((s.index, b.clone(), format!("region on screen {}", s.index)))
        }
        Target::Screen(n) => {
            let s = fresh
                .screens
                .iter()
                .find(|s| s.index == *n)
                .ok_or_else(|| format!("There is no screen {n}; look again."))?;
            Ok((s.index, s.rect.clone(), format!("screen {}", s.index)))
        }
    }
}

fn part_target(fresh: &Seen, e: &Element, what: &str) -> Result<(usize, Rect, String), String> {
    let s = screen_of(&fresh.screens, &e.rect)
        .ok_or_else(|| format!("The {what} is not on any screen."))?;
    let b =
        part_box(&e.rect, &s.rect).ok_or_else(|| format!("The {what} is not on any screen."))?;
    Ok((
        s.index,
        b,
        format!("{what} ({} \"{}\") on screen {}", e.role, e.name, s.index),
    ))
}

/// A screen's picture cut to `bx` (real screen pixels) at its own resolution, scaled down only if its longest side is
/// over `max_side`. The result is a screen whose rect is the box and whose scale is picture pixels per screen pixel,
/// so a place in it maps back to the screen point by the usual offset and scale. With no picture to cut (`png`
/// empty) the box alone is kept, at scale 1.
pub fn crop_screen(src: &Screen, bx: &Rect, max_side: u32) -> Result<Screen, String> {
    use base64::Engine;
    let out = |scale: f64, png: String| Screen {
        index: src.index,
        primary: src.primary,
        rect: bx.clone(),
        scale,
        png,
    };
    if src.png.is_empty() {
        return Ok(out(1.0, String::new()));
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(&src.png)
        .map_err(|e| e.to_string())?;
    let mut img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
    let sc = if src.scale > 0.0 { src.scale } else { 1.0 };
    let x0 = (((bx.x - src.rect.x) as f64 * sc).round() as i64).clamp(0, i64::from(img.width()) - 1)
        as u32;
    let y0 = (((bx.y - src.rect.y) as f64 * sc).round() as i64)
        .clamp(0, i64::from(img.height()) - 1) as u32;
    let w = ((f64::from(bx.width) * sc).round() as u32).clamp(1, img.width() - x0);
    let h = ((f64::from(bx.height) * sc).round() as u32).clamp(1, img.height() - y0);
    img = img.crop_imm(x0, y0, w, h);
    if max_side > 0 && img.width().max(img.height()) > max_side {
        let (nw, nh, _) = fit_size(img.width() as i32, img.height() as i32, max_side);
        img = img.resize_exact(nw as u32, nh as u32, image::imageops::FilterType::Lanczos3);
    }
    let mut png = Vec::new();
    img.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
        .map_err(|e| e.to_string())?;
    let scale = f64::from(img.width()) / f64::from(bx.width.max(1));
    Ok(out(
        scale,
        base64::engine::general_purpose::STANDARD.encode(png),
    ))
}

impl Default for Look {
    fn default() -> Self {
        Self {
            max_side: PICTURE_FULL_SIDE,
            windows_deep: 3,
            max_elements: 600,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Rect {
    pub x: i32,
    pub y: i32,
    pub width: i32,
    pub height: i32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Screen {
    pub index: usize,
    pub primary: bool,
    #[serde(flatten)]
    pub rect: Rect,
    /// The picture's pixels per screen pixel (1.0 = full size).
    pub scale: f64,
    /// The picture as PNG in base64 (empty when no picture was asked for).
    pub png: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Window {
    /// The window's own number on this computer (stays while the window lives).
    pub id: u64,
    pub title: String,
    /// The program's file name ("chrome.exe").
    pub app: String,
    pub pid: u32,
    #[serde(flatten)]
    pub rect: Rect,
    pub focused: bool,
    pub minimized: bool,
    pub maximized: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Element {
    /// The window (`Window::id`) it is in.
    pub window: u64,
    /// What it is, in plain words: "button", "edit", "hyperlink", "check box" ...
    pub role: String,
    pub name: String,
    /// What it holds (a field's text, a slider's number); never a password.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub value: String,
    /// A check box or switch: "on", "off" or "mixed".
    #[serde(skip_serializing_if = "Option::is_none")]
    #[serde(default)]
    pub state: Option<String>,
    #[serde(flatten)]
    pub rect: Rect,
    pub enabled: bool,
    pub focused: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub password: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Seen {
    pub screens: Vec<Screen>,
    pub windows: Vec<Window>,
    pub elements: Vec<Element>,
    /// Something the looker should know (the screen is locked, a window did not answer in time ...).
    pub notes: Vec<String>,
}

/// The longest value or name kept for one part (a document's whole text is not wanted in a look).
#[cfg_attr(not(all(windows, feature = "desktop")), allow(dead_code))]
const MAX_TEXT: usize = 300;

/// Text as a person reads it: icon-font glyphs (private-use characters, as VS Code's icons) are left out, and long
/// text is clipped.
#[cfg_attr(not(all(windows, feature = "desktop")), allow(dead_code))]
pub(crate) fn clip(s: &str) -> String {
    let s: String = s
        .chars()
        .filter(|c| !matches!(*c as u32, 0xE000..=0xF8FF | 0xF0000..=0x10FFFF))
        .collect();
    let s = s.trim();
    match s.char_indices().nth(MAX_TEXT) {
        Some((i, _)) => format!("{}...", &s[..i]),
        None => s.to_string(),
    }
}

/// The plain name of a UI Automation control type (UIA_*ControlTypeId, 50000 up).
pub fn role_name(id: i32) -> &'static str {
    const NAMES: [&str; 41] = [
        "button",
        "calendar",
        "check box",
        "combo box",
        "edit",
        "hyperlink",
        "image",
        "list item",
        "list",
        "menu",
        "menu bar",
        "menu item",
        "progress bar",
        "radio button",
        "scroll bar",
        "slider",
        "spinner",
        "status bar",
        "tab",
        "tab item",
        "text",
        "tool bar",
        "tool tip",
        "tree",
        "tree item",
        "custom",
        "group",
        "thumb",
        "data grid",
        "data item",
        "document",
        "split button",
        "window",
        "pane",
        "header",
        "header item",
        "table",
        "title bar",
        "separator",
        "semantic zoom",
        "app bar",
    ];
    usize::try_from(id - 50000)
        .ok()
        .and_then(|i| NAMES.get(i))
        .copied()
        .unwrap_or("other")
}

/// Whether a part is worth giving: something a person can see and read or use. Unnamed frames (panes, groups,
/// separators, scroll thumbs) only add noise.
pub fn worth_giving(role: &str, name: &str, value: &str, rect: &Rect) -> bool {
    if rect.width <= 1 || rect.height <= 1 {
        return false;
    }
    match role {
        "separator" | "thumb" | "scroll bar" | "title bar" => false,
        "pane" | "group" | "custom" | "window" | "document" | "table" | "data grid" | "tree"
        | "list" | "tool bar" | "menu bar" | "status bar" | "header" | "app bar" | "tab"
        | "semantic zoom" => !name.trim().is_empty(),
        "text" | "image" => !name.trim().is_empty() || !value.trim().is_empty(),
        _ => true,
    }
}

/// Roles whose long runs are folded in a look's list (rows of a list, a tree, a table, a menu, a page of links).
/// Text is never folded: it is what a job reads.
const ROW_ROLES: [&str; 6] = [
    "list item",
    "tree item",
    "data item",
    "menu item",
    "hyperlink",
    "header item",
];

/// A run of rows longer than this is folded in a look.
pub const FOLD_AFTER: usize = 15;
/// How many rows of a folded run are listed (the focused or checked ones are listed as well).
pub const FOLD_SHOW: usize = 10;

/// What a look's list shows of its parts: each entry is one listed part's number, or a folded run
/// (`Fold { role, rows, from, to }`: `rows` rows of that role, with the controls inside them, numbers from..=to).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Row {
    Part(usize),
    Fold {
        role: String,
        rows: usize,
        from: usize,
        to: usize,
    },
}

/// The look's list with long runs of rows folded: a run of more than FOLD_AFTER rows of one role in one window (each
/// row with the controls inside it) keeps its first FOLD_SHOW and any focused or switched-on ones; the rest become
/// one `Fold` line per gap. Numbers
/// never change, so a folded part can still be used by its number.
pub fn fold_rows(elements: &[Element]) -> Vec<Row> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < elements.len() {
        let e = &elements[i];
        if !ROW_ROLES.contains(&e.role.as_str()) {
            out.push(Row::Part(i));
            i += 1;
            continue;
        }
        // The run's units: a row and the controls inside it (a file row and its name field), up to the next row.
        let mut units: Vec<(usize, usize)> = Vec::new();
        let mut at = i;
        while at < elements.len() && elements[at].role == e.role && elements[at].window == e.window
        {
            let mut unit_end = at + 1;
            while unit_end < elements.len()
                && elements[unit_end].role != e.role
                && elements[unit_end].window == e.window
                && holds(&elements[at].rect, &elements[unit_end].rect)
            {
                unit_end += 1;
            }
            units.push((at, unit_end));
            at = unit_end;
        }
        if units.len() <= FOLD_AFTER {
            out.extend((i..at).map(Row::Part));
        } else {
            let mut gap: Option<(usize, usize)> = None;
            for (k, &(from, to)) in units.iter().enumerate() {
                let keep = k < FOLD_SHOW
                    || elements[from..to]
                        .iter()
                        .any(|p| p.focused || p.state.as_deref() == Some("on"));
                if keep {
                    if let Some((first, rows)) = gap.take() {
                        out.push(Row::Fold {
                            role: e.role.clone(),
                            rows,
                            from: first,
                            to: from - 1,
                        });
                    }
                    out.extend((from..to).map(Row::Part));
                } else {
                    gap = Some(gap.map_or((from, 1), |(first, rows)| (first, rows + 1)));
                }
            }
            if let Some((first, rows)) = gap {
                out.push(Row::Fold {
                    role: e.role.clone(),
                    rows,
                    from: first,
                    to: at - 1,
                });
            }
        }
        i = at;
    }
    out
}

/// Whether `inner`'s middle lies in `outer`.
fn holds(outer: &Rect, inner: &Rect) -> bool {
    let (cx, cy) = (inner.x + inner.width / 2, inner.y + inner.height / 2);
    (outer.x..=outer.x + outer.width).contains(&cx)
        && (outer.y..=outer.y + outer.height).contains(&cy)
}

/// Rows as a person reads them. A table row with no name of its own (a Mac row is an unnamed row of unnamed cells,
/// each holding a text and an icon) takes the words inside it as its name ("STEPS.md · Plain Text · 7 Dec"), and its
/// unnamed cells, texts and icons are left out; real controls inside (fields, buttons, check boxes) stay. A focus
/// that more than two rows claim at once (every Mac cell says it has it) is no focus. Done once, right after a look,
/// so every user of the look has the same numbers.
pub fn tidy_rows(elements: Vec<Element>) -> Vec<Element> {
    let is_row = |e: &Element| ROW_ROLES.contains(&e.role.as_str()) && e.role != "hyperlink";
    let false_focus = elements.iter().filter(|e| e.focused && is_row(e)).count() > 2;
    let mut out = Vec::with_capacity(elements.len());
    let mut i = 0;
    while i < elements.len() {
        let mut row = elements[i].clone();
        if false_focus && is_row(&row) {
            row.focused = false;
        }
        i += 1;
        if !is_row(&row) || !row.name.trim().is_empty() {
            out.push(row);
            continue;
        }
        let mut words: Vec<String> = Vec::new();
        let mut kept = Vec::new();
        while i < elements.len()
            && elements[i].window == row.window
            && holds(&row.rect, &elements[i].rect)
        {
            let mut c = elements[i].clone();
            i += 1;
            if false_focus && is_row(&c) {
                c.focused = false;
            }
            let said = if c.name.trim().is_empty() {
                &c.value
            } else {
                &c.name
            };
            match c.role.as_str() {
                "text" => words.push(said.trim().to_string()),
                "image" => {}
                _ if is_row(&c) && c.name.trim().is_empty() => {}
                "edit" => {
                    words.push(c.value.trim().to_string());
                    kept.push(c);
                }
                _ => kept.push(c),
            }
        }
        words.retain(|w| !w.is_empty());
        words.dedup();
        row.name = clip(&words.join(" · "));
        out.push(row);
        out.extend(kept);
    }
    out
}

/// Roles that are not controls or readable text by themselves (frames, pictures, unknown things).
const NOT_CONTROLS: [&str; 9] = [
    "image",
    "group",
    "pane",
    "other",
    "custom",
    "window",
    "document",
    "title bar",
    "tool tip",
];

/// The fewest named controls or texts in the front window for its list to stand without a picture.
const ENOUGH_PARTS: usize = 3;

/// Whether the front window's parts list is enough on its own, so a look sends no picture: it has at least
/// ENOUGH_PARTS named controls or texts, and one of them sits in the middle of the window (a canvas, a game, a remote
/// desktop or a page with no labels has parts only at its edges: the browser's or app's own bars). Decided here, not
/// by the model.
pub fn list_is_enough(seen: &Seen) -> bool {
    let Some(front) = seen.windows.iter().find(|w| !w.minimized) else {
        return false;
    };
    let named: Vec<&Element> = seen
        .elements
        .iter()
        .filter(|e| e.window == front.id)
        .filter(|e| !NOT_CONTROLS.contains(&e.role.as_str()))
        .filter(|e| !e.name.trim().is_empty() || !e.value.trim().is_empty())
        .collect();
    if named.len() < ENOUGH_PARTS {
        return false;
    }
    // The middle half of the window, each way.
    let w = &front.rect;
    let (left, right) = (w.x + w.width / 4, w.x + w.width * 3 / 4);
    let (top, bottom) = (w.y + w.height / 4, w.y + w.height * 3 / 4);
    named.iter().any(|e| {
        let (cx, cy) = (e.rect.x + e.rect.width / 2, e.rect.y + e.rect.height / 2);
        (left..=right).contains(&cx) && (top..=bottom).contains(&cy)
    })
}

/// Does a look ("see") or an act ("act") in this process.
pub fn here(op: &str, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    match op {
        "see" => {
            let look: Look = serde_json::from_value(args.clone()).unwrap_or_default();
            see(&look).and_then(|s| serde_json::to_value(s).map_err(|e| e.to_string()))
        }
        "act" => crate::screen_act::act(args),
        // K4: the owner's hands now, for a lesson (screen_input.rs).
        "input" => crate::screen_input::poll(),
        other => Err(format!("The screen cannot \"{other}\".")),
    }
}

/// A look or an act for the voice: done here, or by the screen helper in the signed-in session when this master has
/// no screen (Windows session 0). `"via": "helper"` sends it to the helper anyway (checks).
pub fn run(op: &str, args: &serde_json::Value) -> Result<serde_json::Value, String> {
    // A helper with administrator rights (approved once) can use every window: it goes first when linked.
    if args["via"] == "helper" || session_zero() || crate::screen_helper::raised_linked() {
        crate::screen_helper::ask(op, args)
    } else {
        here(op, args)
    }
}

#[cfg(all(windows, feature = "desktop"))]
pub(crate) use imp::{
    locked, program as program_of, raised_above_us, raised_here, session_zero, window_title,
};

#[cfg(not(all(windows, feature = "desktop")))]
pub(crate) fn session_zero() -> bool {
    false
}

/// A look at the screen. Done on a thread of its own with a time limit: a program that hangs must not hang the
/// voice (its parts are then left out and a note says so).
/// The windows on screen, front first, as (owner's pid, place): pixels on Windows and Linux, points on the Mac. None
/// where other windows cannot be known (Wayland, a server without a desktop).
pub fn front_windows() -> Option<Vec<(u32, Rect)>> {
    imp::front_windows()
}

pub fn see(look: &Look) -> Result<Seen, String> {
    imp::see(look).map(|mut s| {
        s.elements = tidy_rows(std::mem::take(&mut s.elements));
        s
    })
}

#[cfg(all(windows, feature = "desktop"))]
mod imp {
    use super::{Element, Look, Rect, Screen, Seen, Window, clip, role_name, worth_giving};
    use base64::Engine;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};
    use windows::Win32::Foundation::{HANDLE, HWND, LPARAM, RECT};
    use windows::Win32::Graphics::Dwm::{DWMWA_CLOAKED, DwmGetWindowAttribute};
    use windows::Win32::Graphics::Gdi::{
        BI_RGB, BITMAPINFO, BITMAPINFOHEADER, CAPTUREBLT, CreateCompatibleBitmap,
        CreateCompatibleDC, DIB_RGB_COLORS, DeleteDC, DeleteObject, EnumDisplayMonitors, GetDC,
        GetDIBits, GetMonitorInfoW, HALFTONE, HDC, HMONITOR, MONITORINFO, ReleaseDC, SRCCOPY,
        SelectObject, SetStretchBltMode, StretchBlt,
    };
    use windows::Win32::Security::{
        GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation,
    };
    use windows::Win32::System::Com::{
        CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx,
        CoUninitialize,
    };
    use windows::Win32::System::RemoteDesktop::ProcessIdToSessionId;
    use windows::Win32::System::StationsAndDesktops::{
        CloseDesktop, DESKTOP_CONTROL_FLAGS, DESKTOP_READOBJECTS, OpenInputDesktop,
    };
    use windows::Win32::System::Threading::{
        GetCurrentProcess, GetCurrentProcessId, OpenProcess, OpenProcessToken, PROCESS_NAME_WIN32,
        PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
    };
    use windows::Win32::System::Variant::{
        VARENUM, VARIANT, VT_BOOL, VT_BSTR, VT_I4, VariantClear,
    };
    use windows::Win32::UI::Accessibility::*;
    use windows::Win32::UI::HiDpi::{
        DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2, SetThreadDpiAwarenessContext,
    };
    use windows::Win32::UI::WindowsAndMessaging::{
        EnumWindows, GWL_EXSTYLE, GetForegroundWindow, GetWindowLongW, GetWindowRect,
        GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsIconic, IsWindowVisible,
        IsZoomed, MONITORINFOF_PRIMARY, WS_EX_TOOLWINDOW, WS_EX_TRANSPARENT,
    };
    use windows::core::BOOL;

    /// How long the parts of all front windows may take.
    const PARTS_TIME: Duration = Duration::from_secs(6);

    pub fn see(look: &Look) -> Result<Seen, String> {
        if session_zero() {
            return Err("This computer's Jagnar runs with nobody signed in on its screen, so there is no screen to \
                        see. Sign in on the computer, and it can see and use it."
                .into());
        }
        let look = look.clone();
        let (tx, rx) = mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(look_here(&look));
        });
        rx.recv_timeout(PARTS_TIME + Duration::from_secs(10))
            .map_err(|_| "The screen did not answer in time.".to_string())?
    }

    fn look_here(look: &Look) -> Result<Seen, String> {
        // Real pixels on every screen, whatever the scaling (this thread only).
        // SAFETY: changes this thread's DPI awareness, which only this look uses.
        unsafe { SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2) };
        let mut notes = Vec::new();
        if locked() {
            notes.push(
                "The screen is locked: the picture shows the lock screen, not the desktop.".into(),
            );
        }
        let screens = screens(look.max_side)?;
        let windows = windows();
        let elements = if look.windows_deep > 0 && look.max_elements > 0 {
            let front: Vec<(u64, String, u32)> = windows
                .iter()
                .filter(|w| !w.minimized)
                .take(look.windows_deep)
                .map(|w| (w.id, w.title.clone(), w.pid))
                .collect();
            parts(&front, look.max_elements, &mut notes)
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

    /// Whether this process runs in session 0 (services, a task started at boot): no screen there.
    pub fn session_zero() -> bool {
        let mut session = 0u32;
        // SAFETY: plain query of this process's session.
        unsafe { ProcessIdToSessionId(GetCurrentProcessId(), &mut session) }.is_ok() && session == 0
    }

    /// A window's title by its id (empty for a gone one).
    pub fn window_title(id: u64) -> String {
        let h = HWND(id as usize as *mut _);
        // SAFETY: plain queries on a handle that may be gone (they then give nothing).
        unsafe {
            let mut buf = vec![0u16; GetWindowTextLengthW(h).max(0) as usize + 1];
            let got = GetWindowTextW(h, &mut buf);
            clip(&String::from_utf16_lossy(&buf[..got.max(0) as usize]))
        }
    }

    pub fn locked() -> bool {
        // SAFETY: opens and closes a handle to the desktop that gets input; failing means it is the secure desktop.
        match unsafe { OpenInputDesktop(DESKTOP_CONTROL_FLAGS(0), false, DESKTOP_READOBJECTS) } {
            Ok(d) => {
                let _ = unsafe { CloseDesktop(d) };
                false
            }
            Err(_) => true,
        }
    }

    fn rect(r: &RECT) -> Rect {
        Rect {
            x: r.left,
            y: r.top,
            width: r.right - r.left,
            height: r.bottom - r.top,
        }
    }

    // ---- Pictures ----

    fn screens(max_side: u32) -> Result<Vec<Screen>, String> {
        unsafe extern "system" fn each(m: HMONITOR, _: HDC, _: *mut RECT, data: LPARAM) -> BOOL {
            // SAFETY: data is the Vec handed to EnumDisplayMonitors below, alive for the whole call.
            let list = unsafe { &mut *(data.0 as *mut Vec<(Rect, bool)>) };
            let mut info = MONITORINFO {
                cbSize: size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            if unsafe { GetMonitorInfoW(m, &mut info) }.as_bool() {
                list.push((
                    rect(&info.rcMonitor),
                    info.dwFlags & MONITORINFOF_PRIMARY != 0,
                ));
            }
            true.into()
        }
        let mut found: Vec<(Rect, bool)> = Vec::new();
        // SAFETY: the callback only touches `found`, which outlives the call.
        unsafe {
            let _ = EnumDisplayMonitors(
                None,
                None,
                Some(each),
                LPARAM(&mut found as *mut _ as isize),
            );
        }
        if found.is_empty() {
            return Err("No screen was found on this computer.".into());
        }
        // The main screen first, then left to right.
        found.sort_by_key(|(r, primary)| (!primary, r.x, r.y));
        found
            .into_iter()
            .enumerate()
            .map(|(index, (rect, primary))| {
                let (scale, png) = if max_side == 0 {
                    (1.0, String::new())
                } else {
                    let (scale, png) = shot(&rect, max_side)?;
                    (scale, base64::engine::general_purpose::STANDARD.encode(png))
                };
                Ok(Screen {
                    index,
                    primary,
                    rect,
                    scale,
                    png,
                })
            })
            .collect()
    }

    /// The picture's size for a screen: the longest side at most `max_side`, never larger than the screen.
    pub(super) fn fit(width: i32, height: i32, max_side: u32) -> (i32, i32, f64) {
        super::fit_size(width, height, max_side)
    }

    fn shot(r: &Rect, max_side: u32) -> Result<(f64, Vec<u8>), String> {
        let (w, h, scale) = fit(r.width, r.height, max_side);
        // SAFETY: plain GDI: every handle made here is released before returning.
        unsafe {
            let screen = GetDC(None);
            let mem = CreateCompatibleDC(Some(screen));
            let bmp = CreateCompatibleBitmap(screen, w, h);
            let old = SelectObject(mem, bmp.into());
            SetStretchBltMode(mem, HALFTONE);
            let copied = StretchBlt(
                mem,
                0,
                0,
                w,
                h,
                Some(screen),
                r.x,
                r.y,
                r.width,
                r.height,
                SRCCOPY | CAPTUREBLT,
            )
            .as_bool();
            let mut info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER {
                    biSize: size_of::<BITMAPINFOHEADER>() as u32,
                    biWidth: w,
                    biHeight: -h, // top row first
                    biPlanes: 1,
                    biBitCount: 32,
                    biCompression: BI_RGB.0,
                    ..Default::default()
                },
                ..Default::default()
            };
            let mut bgra = vec![0u8; (w * h * 4) as usize];
            SelectObject(mem, old);
            let rows = GetDIBits(
                mem,
                bmp,
                0,
                h as u32,
                Some(bgra.as_mut_ptr().cast()),
                &mut info,
                DIB_RGB_COLORS,
            );
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(mem);
            ReleaseDC(None, screen);
            if !copied || rows == 0 {
                return Err("The screen's picture could not be taken.".into());
            }
            let mut rgb = Vec::with_capacity((w * h * 3) as usize);
            for px in bgra.as_chunks::<4>().0 {
                rgb.extend_from_slice(&[px[2], px[1], px[0]]);
            }
            Ok((scale, png(w as u32, h as u32, &rgb)?))
        }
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

    // ---- Windows ----

    fn windows() -> Vec<Window> {
        unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> BOOL {
            // SAFETY: data is the Vec handed to EnumWindows below.
            let list = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
            list.push(hwnd);
            true.into()
        }
        let mut all: Vec<HWND> = Vec::new();
        // SAFETY: the callback only pushes into `all`. EnumWindows gives top-level windows front first.
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
        }
        // SAFETY: plain window queries on handles that may vanish meanwhile (each call then just fails).
        let front = unsafe { GetForegroundWindow() };
        all.into_iter()
            .filter_map(|h| unsafe {
                if !IsWindowVisible(h).as_bool()
                    || GetWindowLongW(h, GWL_EXSTYLE) as u32 & WS_EX_TOOLWINDOW.0 != 0
                {
                    return None;
                }
                let mut cloaked = 0u32;
                let _ = DwmGetWindowAttribute(
                    h,
                    DWMWA_CLOAKED,
                    &mut cloaked as *mut _ as *mut _,
                    size_of::<u32>() as u32,
                );
                if cloaked != 0 {
                    return None; // on another virtual desktop, or a hidden store app
                }
                let len = GetWindowTextLengthW(h);
                if len <= 0 {
                    return None;
                }
                let mut buf = vec![0u16; len as usize + 1];
                let got = GetWindowTextW(h, &mut buf);
                let title = String::from_utf16_lossy(&buf[..got.max(0) as usize]);
                let mut r = RECT::default();
                let _ = GetWindowRect(h, &mut r);
                let mut pid = 0u32;
                GetWindowThreadProcessId(h, Some(&mut pid));
                Some(Window {
                    id: h.0 as usize as u64,
                    title: clip(&title),
                    app: program(pid),
                    pid,
                    rect: rect(&r),
                    focused: h == front,
                    minimized: IsIconic(h).as_bool(),
                    maximized: IsZoomed(h).as_bool(),
                })
            })
            .collect()
    }

    /// The windows on screen, front first, as (owner's pid, place in pixels), for the face's "is Jagnar covered"
    /// check (window_cover.rs): visible, not minimized, not on another virtual desktop, not a tool window and not a
    /// click-through overlay (a game or GPU overlay covers the screen without hiding anything).
    pub fn front_windows() -> Option<Vec<(u32, Rect)>> {
        unsafe extern "system" fn each(hwnd: HWND, data: LPARAM) -> BOOL {
            // SAFETY: data is the Vec handed to EnumWindows below.
            let list = unsafe { &mut *(data.0 as *mut Vec<HWND>) };
            list.push(hwnd);
            true.into()
        }
        let mut all: Vec<HWND> = Vec::new();
        // SAFETY: the callback only pushes into `all`. EnumWindows gives top-level windows front first.
        unsafe {
            let _ = EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize));
        }
        // SAFETY: plain window queries on handles that may vanish meanwhile (each call then just fails).
        Some(
            all.into_iter()
                .filter_map(|h| unsafe {
                    let ex = GetWindowLongW(h, GWL_EXSTYLE) as u32;
                    if !IsWindowVisible(h).as_bool()
                        || IsIconic(h).as_bool()
                        || ex & WS_EX_TOOLWINDOW.0 != 0
                        || ex & WS_EX_TRANSPARENT.0 != 0
                        || GetWindowTextLengthW(h) <= 0
                    {
                        return None;
                    }
                    let mut cloaked = 0u32;
                    let _ = DwmGetWindowAttribute(
                        h,
                        DWMWA_CLOAKED,
                        &mut cloaked as *mut _ as *mut _,
                        size_of::<u32>() as u32,
                    );
                    if cloaked != 0 {
                        return None;
                    }
                    let mut r = RECT::default();
                    let _ = GetWindowRect(h, &mut r);
                    let mut pid = 0u32;
                    GetWindowThreadProcessId(h, Some(&mut pid));
                    Some((pid, rect(&r)))
                })
                .collect(),
        )
    }

    pub fn program(pid: u32) -> String {
        // SAFETY: a query-only handle, closed when dropped by `windows`' Owned wrapper below.
        unsafe {
            let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return String::new();
            };
            let p = windows::core::Owned::new(p);
            let mut buf = vec![0u16; 1024];
            let mut len = buf.len() as u32;
            if QueryFullProcessImageNameW(
                *p,
                PROCESS_NAME_WIN32,
                windows::core::PWSTR(buf.as_mut_ptr()),
                &mut len,
            )
            .is_err()
            {
                return String::new();
            }
            let path = String::from_utf16_lossy(&buf[..len as usize]);
            path.rsplit(['\\', '/']).next().unwrap_or("").to_string()
        }
    }

    // ---- Parts (UI Automation) ----

    /// A window giving fewer parts than this is asked again once (see `parts`).
    const FEW_PARTS: usize = 12;

    /// Whether a program runs as administrator while this Jagnar does not (Windows then keeps it from being read or
    /// driven).
    /// Whether this process runs with administrator rights.
    pub fn raised_here() -> bool {
        // SAFETY: the pseudo handle of this process needs no closing.
        raised(unsafe { GetCurrentProcess() }) == Some(true)
    }

    pub fn raised_above_us(pid: u32) -> bool {
        // SAFETY: the pseudo handle of this process needs no closing; the other is closed when dropped.
        unsafe {
            if raised(GetCurrentProcess()) == Some(true) {
                return false;
            }
            let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
                return false;
            };
            let p = windows::core::Owned::new(p);
            raised(*p) == Some(true)
        }
    }

    fn raised(process: HANDLE) -> Option<bool> {
        {
            // SAFETY: a query-only token, closed when dropped.
            unsafe {
                let mut token = HANDLE::default();
                OpenProcessToken(process, TOKEN_QUERY, &mut token).ok()?;
                let token = windows::core::Owned::new(token);
                let mut e = TOKEN_ELEVATION::default();
                let mut len = 0u32;
                GetTokenInformation(
                    *token,
                    TokenElevation,
                    Some(&mut e as *mut _ as *mut _),
                    size_of::<TOKEN_ELEVATION>() as u32,
                    &mut len,
                )
                .ok()?;
                Some(e.TokenIsElevated != 0)
            }
        }
    }

    fn parts(front: &[(u64, String, u32)], max: usize, notes: &mut Vec<String>) -> Vec<Element> {
        // SAFETY: COM on this look's own thread, undone at the end.
        let com = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let mut out = Vec::new();
        let started = Instant::now();
        match unsafe {
            CoCreateInstance::<_, IUIAutomation>(&CUIAutomation, None, CLSCTX_INPROC_SERVER)
        } {
            Ok(uia) => {
                for (i, (id, title, pid)) in front.iter().enumerate() {
                    if out.len() >= max {
                        break;
                    }
                    if started.elapsed() > PARTS_TIME {
                        notes.push(format!(
                            "Only the parts of the first {i} windows were read (the rest took too long)."
                        ));
                        break;
                    }
                    let room = max - out.len();
                    let mut got = window_parts(&uia, *id, room);
                    // Chromium and Electron programs (browsers, VS Code ...) build their parts only once something
                    // asks for them: a window that gave almost nothing is asked once more after a moment.
                    if got.as_ref().is_ok_and(|g| g.len() < FEW_PARTS)
                        && started.elapsed() < PARTS_TIME / 2
                    {
                        std::thread::sleep(Duration::from_millis(600));
                        got = window_parts(&uia, *id, room);
                    }
                    match got {
                        Ok(g) if g.is_empty() && raised_above_us(*pid) => notes.push(format!(
                            "\"{title}\" runs as administrator, so Windows keeps it from Jagnar. Say yes once to let Jagnar use such windows (Windows asks its admin question once; or jagnar-master screen-admin on)."
                        )),
                        Ok(g) => out.extend(g),
                        Err(e) => notes.push(format!("The parts of \"{title}\" could not be read: {e}")),
                    }
                }
                if out.len() >= max {
                    notes.push(format!("Only the first {max} parts were given."));
                }
            }
            Err(e) => notes.push(format!("The screen's parts could not be read: {e}")),
        }
        if com.is_ok() {
            unsafe { CoUninitialize() };
        }
        out
    }

    fn window_parts(
        uia: &IUIAutomation,
        id: u64,
        room: usize,
    ) -> windows::core::Result<Vec<Element>> {
        let mut out = Vec::new();
        // SAFETY: COM calls on interfaces this thread made; VARIANTs are cleared after reading.
        unsafe {
            let cache = uia.CreateCacheRequest()?;
            for p in [
                UIA_NamePropertyId,
                UIA_ControlTypePropertyId,
                UIA_BoundingRectanglePropertyId,
                UIA_IsEnabledPropertyId,
                UIA_HasKeyboardFocusPropertyId,
                UIA_IsOffscreenPropertyId,
                UIA_IsPasswordPropertyId,
                UIA_ValueValuePropertyId,
                UIA_ToggleToggleStatePropertyId,
                UIA_IsValuePatternAvailablePropertyId,
                UIA_IsTogglePatternAvailablePropertyId,
            ] {
                cache.AddProperty(p)?;
            }
            let hwnd = HWND(id as usize as *mut _);
            let root = uia.ElementFromHandle(hwnd)?;
            let found = root.FindAllBuildCache(
                TreeScope_Descendants,
                &uia.ControlViewCondition()?,
                &cache,
            )?;
            for i in 0..found.Length()? {
                if out.len() >= room {
                    break;
                }
                let Ok(e) = found.GetElement(i) else { continue };
                if e.CachedIsOffscreen().map(|b| b.as_bool()).unwrap_or(false) {
                    continue;
                }
                let role = role_name(e.CachedControlType().map(|t| t.0).unwrap_or(0));
                let name = clip(&e.CachedName().map(|b| b.to_string()).unwrap_or_default());
                let password = e.CachedIsPassword().map(|b| b.as_bool()).unwrap_or(false);
                let has = |p| matches!(read(&e, p), Got::Number(1));
                let value = if password || !has(UIA_IsValuePatternAvailablePropertyId) {
                    String::new()
                } else {
                    match read(&e, UIA_ValueValuePropertyId) {
                        Got::Text(t) => clip(&t),
                        _ => String::new(),
                    }
                };
                let toggle = if has(UIA_IsTogglePatternAvailablePropertyId) {
                    read(&e, UIA_ToggleToggleStatePropertyId)
                } else {
                    Got::Nothing
                };
                let state = match toggle {
                    Got::Number(0) => Some("off"),
                    Got::Number(1) => Some("on"),
                    Got::Number(2) => Some("mixed"),
                    _ => None,
                };
                let r = rect(&e.CachedBoundingRectangle().unwrap_or_default());
                if !worth_giving(role, &name, &value, &r) {
                    continue;
                }
                out.push(Element {
                    window: id,
                    role: role.to_string(),
                    // A name the same as the value says nothing more.
                    value: if value == name { String::new() } else { value },
                    name,
                    state: state.map(str::to_string),
                    rect: r,
                    enabled: e.CachedIsEnabled().map(|b| b.as_bool()).unwrap_or(true),
                    focused: e
                        .CachedHasKeyboardFocus()
                        .map(|b| b.as_bool())
                        .unwrap_or(false),
                    password,
                });
            }
        }
        Ok(out)
    }

    enum Got {
        Text(String),
        Number(i32),
        Nothing,
    }

    /// A cached property's value (text, number or yes/no), read from its VARIANT and cleared.
    unsafe fn read(e: &IUIAutomationElement, id: UIA_PROPERTY_ID) -> Got {
        let Ok(mut v) = (unsafe { e.GetCachedPropertyValue(id) }) else {
            return Got::Nothing;
        };
        let got = unsafe { variant(&v) };
        let _ = unsafe { VariantClear(&mut v) };
        got
    }

    unsafe fn variant(v: &VARIANT) -> Got {
        // SAFETY: the union member read is the one `vt` names.
        unsafe {
            let inner = &v.Anonymous.Anonymous;
            match VARENUM(inner.vt.0) {
                VT_BSTR => Got::Text(inner.Anonymous.bstrVal.to_string()),
                VT_I4 => Got::Number(inner.Anonymous.lVal),
                VT_BOOL => Got::Number((inner.Anonymous.boolVal.0 != 0) as i32),
                _ => Got::Nothing,
            }
        }
    }
}

#[cfg(all(target_os = "macos", feature = "desktop"))]
mod imp {
    pub use crate::screen_mac::{front_windows, see};
}

#[cfg(all(target_os = "linux", feature = "desktop"))]
mod imp {
    pub use crate::screen_linux::{front_windows, see};
}

#[cfg(not(any(
    all(windows, feature = "desktop"),
    all(target_os = "macos", feature = "desktop"),
    all(target_os = "linux", feature = "desktop")
)))]
mod imp {
    use super::{Look, Seen};

    pub fn front_windows() -> Option<Vec<(u32, super::Rect)>> {
        None
    }

    pub fn see(_: &Look) -> Result<Seen, String> {
        Err("This Jagnar has no screen to see (a server without a desktop).".into())
    }
}

// ---- Only what changed (plan step 75) ----

/// The width of the grey thumbnail a picture is compared by (its height follows the picture's shape).
const THUMB_WIDTH: u32 = 320;
/// The side of a comparison tile in thumbnail pixels.
const TILE: u32 = 8;
/// How much a thumbnail pixel's grey may differ before it counts as changed.
const PIXEL_TOLERANCE: u8 = 10;
/// The margin round a changed box, in tiles.
const BOX_MARGIN_TILES: u32 = 1;
/// A changed area over this share of the picture is sent as the whole picture.
const WHOLE_ABOVE: f64 = 0.5;

/// A picture as a small grey grid: about 320 x 180 bytes for a wide screen, all that is kept of a past picture.
pub struct Frame {
    w: u32,
    h: u32,
    luma: Vec<u8>,
}

impl Frame {
    /// The thumbnail of a PNG in base64.
    pub fn of_png(b64: &str) -> Result<Self, String> {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .map_err(|e| e.to_string())?;
        let img = image::load_from_memory(&bytes).map_err(|e| e.to_string())?;
        let w = THUMB_WIDTH.min(img.width()).max(1);
        let h = ((u64::from(img.height()) * u64::from(w) / u64::from(img.width().max(1))) as u32)
            .max(1);
        let small = img
            .resize_exact(w, h, image::imageops::FilterType::Triangle)
            .to_luma8();
        Ok(Self {
            w,
            h,
            luma: small.into_raw(),
        })
    }
}

/// The area that changed between two thumbnails as fractions (left, top, right, bottom) of the picture: the changed
/// tiles joined into one box with a margin, clamped to the picture. `None` when nothing changed beyond the tolerance.
pub fn changed_area(prev: &Frame, now: &Frame) -> Option<(f64, f64, f64, f64)> {
    if prev.w != now.w || prev.h != now.h {
        return Some((0.0, 0.0, 1.0, 1.0));
    }
    let mut found: Option<(u32, u32, u32, u32)> = None;
    for y in 0..now.h {
        for x in 0..now.w {
            let i = (y * now.w + x) as usize;
            if prev.luma[i].abs_diff(now.luma[i]) > PIXEL_TOLERANCE {
                let (tx, ty) = (x / TILE, y / TILE);
                found = Some(match found {
                    None => (tx, ty, tx, ty),
                    Some((a, b, c, d)) => (a.min(tx), b.min(ty), c.max(tx), d.max(ty)),
                });
            }
        }
    }
    let (tx0, ty0, tx1, ty1) = found?;
    let m = BOX_MARGIN_TILES;
    let x0 = tx0.saturating_sub(m) * TILE;
    let y0 = ty0.saturating_sub(m) * TILE;
    let x1 = ((tx1 + 1 + m) * TILE).min(now.w);
    let y1 = ((ty1 + 1 + m) * TILE).min(now.h);
    Some((
        f64::from(x0) / f64::from(now.w),
        f64::from(y0) / f64::from(now.h),
        f64::from(x1) / f64::from(now.w),
        f64::from(y1) / f64::from(now.h),
    ))
}

/// What a screen's last picture is remembered by, for the next look at the same screen or target.
pub struct Reference {
    /// When the picture it was last compared against was taken ("14:03:22").
    at: String,
    frame: Frame,
    /// The screen area the thumbnail covers (a different area is never compared).
    rect: Rect,
    /// The area and scale of the picture last sent, which places in the text refer to.
    shown_rect: Rect,
    shown_scale: f64,
}

/// What one screen's look became.
#[derive(Debug, Clone, PartialEq)]
pub enum Seeing {
    /// The whole picture (the first look, `fresh`, a large change, or no picture to compare).
    Whole,
    /// Nothing changed since this time; no picture is sent.
    Same { since: String },
    /// Only the changed box is sent; the rest is the same as at this time.
    Box { since: String },
}

/// Compares a screen's picture with the one remembered under `key` and says what to send: the screen as given (whole),
/// the screen with its picture removed (same, placed as the last picture was), or the screen cut to the changed box
/// (its rect is the box and its scale is picture pixels per screen pixel, as for a targeted look). `now` is the time
/// shown to the model.
pub fn watch_screen(
    refs: &mut std::collections::HashMap<String, Reference>,
    key: &str,
    src: Screen,
    fresh: bool,
    max_side: u32,
    now: &str,
) -> Result<(Screen, Seeing), String> {
    if src.png.is_empty() {
        return Ok((src, Seeing::Whole));
    }
    let frame = Frame::of_png(&src.png)?;
    let keep_whole =
        |refs: &mut std::collections::HashMap<String, Reference>, src: Screen, frame: Frame| {
            refs.insert(
                key.to_string(),
                Reference {
                    at: now.to_string(),
                    frame,
                    rect: src.rect.clone(),
                    shown_rect: src.rect.clone(),
                    shown_scale: src.scale,
                },
            );
            (src, Seeing::Whole)
        };
    let prev = refs.get(key).filter(|p| p.rect == src.rect);
    let Some(prev) = prev.filter(|_| !fresh) else {
        return Ok(keep_whole(refs, src, frame));
    };
    let since = prev.at.clone();
    let Some((fx0, fy0, fx1, fy1)) = changed_area(&prev.frame, &frame) else {
        let mut same = src;
        same.png.clear();
        same.rect = prev.shown_rect.clone();
        same.scale = prev.shown_scale;
        return Ok((same, Seeing::Same { since }));
    };
    if (fx1 - fx0) * (fy1 - fy0) > WHOLE_ABOVE {
        return Ok(keep_whole(refs, src, frame));
    }
    let (sw, sh) = (f64::from(src.rect.width), f64::from(src.rect.height));
    let x0 = (fx0 * sw).floor() as i32;
    let y0 = (fy0 * sh).floor() as i32;
    let x1 = ((fx1 * sw).ceil() as i32).min(src.rect.width);
    let y1 = ((fy1 * sh).ceil() as i32).min(src.rect.height);
    let bx = Rect {
        x: src.rect.x + x0,
        y: src.rect.y + y0,
        width: (x1 - x0).max(1),
        height: (y1 - y0).max(1),
    };
    let one = crop_screen(&src, &bx, max_side)?;
    refs.insert(
        key.to_string(),
        Reference {
            at: now.to_string(),
            frame,
            rect: src.rect.clone(),
            shown_rect: one.rect.clone(),
            shown_scale: one.scale,
        },
    );
    Ok((one, Seeing::Box { since }))
}

/// The line a look's text starts with for a screen that was not sent whole (nothing for a whole picture).
pub fn change_note(index: usize, seeing: &Seeing, shown: &Screen) -> Option<String> {
    match seeing {
        Seeing::Whole => None,
        Seeing::Same { since } => Some(format!(
            "No change since {since} on screen {index}: no picture is sent; the picture you have is still right."
        )),
        Seeing::Box { since } => Some(format!(
            "Only the changed box {},{} {}x{} of screen {index} is shown; the rest is the same as at {since}. Places in the text are in this box's picture; look with fresh: true for the whole picture.",
            shown.rect.x, shown.rect.y, shown.rect.width, shown.rect.height
        )),
    }
}

// ---- screen_wait ----

/// Where a wait gets its looks, its clock and its sleep from (the real screen, or a fake in tests).
pub trait Watch {
    /// A text-only look.
    fn look(&mut self) -> Result<Seen, String>;
    /// Milliseconds on a clock that only goes forward.
    fn now_ms(&mut self) -> u64;
    fn sleep_ms(&mut self, ms: u64);
}

/// How often a wait looks.
pub const WAIT_EVERY_MS: u64 = 500;
pub const WAIT_DEFAULT_S: f64 = 20.0;
pub const WAIT_MAX_S: f64 = 120.0;

/// A part, found again in each look: by its role and exact name (a number from the last look) or by a piece of its name.
#[derive(Debug, Clone, PartialEq)]
pub struct PartRef {
    pub role: Option<String>,
    pub name: String,
}

impl PartRef {
    fn find<'a>(&self, seen: &'a Seen) -> Option<&'a Element> {
        let q = self.name.to_lowercase();
        seen.elements.iter().find(|e| match &self.role {
            Some(r) => &e.role == r && e.name.to_lowercase() == q,
            None => e.name.to_lowercase().contains(&q),
        })
    }
}

/// What a wait is for; the wait ends when any of them holds.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Until {
    pub text_shows: Option<String>,
    pub text_gone: Option<String>,
    pub part_changes: Option<PartRef>,
    pub window_opens: Option<String>,
}

impl Until {
    pub fn is_empty(&self) -> bool {
        self.text_shows.is_none()
            && self.text_gone.is_none()
            && self.part_changes.is_none()
            && self.window_opens.is_none()
    }
}

/// How a wait ended.
pub struct WaitEnd {
    pub met: bool,
    pub after_ms: u64,
    /// What happened, in a sentence.
    pub what: String,
    /// The last look.
    pub seen: Seen,
}

/// Whether `text` shows in a window title or in a part's name or value (case does not matter).
pub fn text_in(seen: &Seen, text: &str) -> bool {
    let q = text.trim().to_lowercase();
    !q.is_empty()
        && (seen
            .windows
            .iter()
            .any(|w| w.title.to_lowercase().contains(&q))
            || seen
                .elements
                .iter()
                .any(|e| e.name.to_lowercase().contains(&q) || e.value.to_lowercase().contains(&q)))
}

/// What a part says, for telling that it changed.
fn part_state(e: Option<&Element>) -> String {
    match e {
        None => "(gone)".into(),
        Some(e) => format!("{}|{}|{:?}|{}", e.name, e.value, e.state, e.enabled),
    }
}

/// Looks every half second until one of `until` holds or `timeout_s` has passed. Looks are text only.
pub fn wait_for(src: &mut impl Watch, until: &Until, timeout_s: f64) -> Result<WaitEnd, String> {
    let limit = (timeout_s.clamp(0.5, WAIT_MAX_S) * 1000.0) as u64;
    let start = src.now_ms();
    let mut first: Option<(String, Vec<u64>)> = None;
    loop {
        let seen = src.look()?;
        let after = src.now_ms().saturating_sub(start);
        let secs = format!("{:.1} s", after as f64 / 1000.0);
        if first.is_none() {
            first = Some((
                until
                    .part_changes
                    .as_ref()
                    .map(|p| part_state(p.find(&seen)))
                    .unwrap_or_default(),
                seen.windows.iter().map(|w| w.id).collect(),
            ));
        }
        let (base_part, base_windows) = first.as_ref().expect("set above");
        let mut hit: Option<String> = None;
        if let Some(t) = &until.text_shows
            && text_in(&seen, t)
        {
            hit = Some(if after < WAIT_EVERY_MS {
                format!("The text \"{t}\" was already showing")
            } else {
                format!("The text \"{t}\" showed after {secs}")
            });
        }
        if hit.is_none()
            && let Some(t) = &until.text_gone
            && !text_in(&seen, t)
        {
            hit = Some(if after < WAIT_EVERY_MS {
                format!("The text \"{t}\" was not showing")
            } else {
                format!("The text \"{t}\" went after {secs}")
            });
        }
        if hit.is_none()
            && let Some(p) = &until.part_changes
        {
            let now = part_state(p.find(&seen));
            if &now != base_part {
                hit = Some(format!("The part \"{}\" changed after {secs}", p.name));
            }
        }
        if hit.is_none()
            && let Some(t) = &until.window_opens
        {
            let q = t.trim().to_lowercase();
            if !q.is_empty()
                && seen
                    .windows
                    .iter()
                    .any(|w| w.title.to_lowercase().contains(&q) && !base_windows.contains(&w.id))
            {
                hit = Some(format!(
                    "A window with \"{t}\" in its title opened after {secs}"
                ));
            }
        }
        if let Some(what) = hit {
            return Ok(WaitEnd {
                met: true,
                after_ms: after,
                what,
                seen,
            });
        }
        if after >= limit {
            let mut what = format!("Nothing happened in {:.0} s", limit as f64 / 1000.0);
            if let Some(t) = &until.window_opens {
                let q = t.trim().to_lowercase();
                if !q.is_empty()
                    && seen.windows.iter().any(|w| {
                        w.title.to_lowercase().contains(&q) && base_windows.contains(&w.id)
                    })
                {
                    what.push_str(" (a window with that title was already open when the wait began; only new windows count)");
                }
            }
            return Ok(WaitEnd {
                met: false,
                after_ms: after,
                what,
                seen,
            });
        }
        src.sleep_ms(WAIT_EVERY_MS);
    }
}

// ---- Voice hands step 6: secrets never reach a model ---------------------------------------------------------------

/// What a hidden value reads as.
pub const HIDDEN: &str = "(hidden)";

/// Whether a field's name says it holds a security code or a one-time code (its value is hidden in every look).
fn names_a_code(name: &str) -> bool {
    let n = name.to_lowercase();
    [
        "cvc",
        "cvv",
        "csc",
        "cid",
        "security code",
        "card code",
        "one-time",
        "one time",
        "otp",
        "verification code",
        "authentication code",
        "2fa",
        "passcode",
        "pin",
    ]
    .iter()
    .any(|w| {
        n.match_indices(w).any(|(i, _)| {
            let before = n[..i].chars().next_back();
            let after = n[i + w.len()..].chars().next();
            !before.is_some_and(char::is_alphanumeric) && !after.is_some_and(char::is_alphanumeric)
        })
    })
}

/// Text with every card number in it (12 to 19 digits, spaces or dashes between, passing the Luhn check) shown as
/// "•••• 4417". Some(new text) when one was found.
pub fn mask_cards(text: &str) -> Option<String> {
    let chars: Vec<char> = text.chars().collect();
    let mut out = String::new();
    let mut found = false;
    let mut i = 0;
    while i < chars.len() {
        let starts = chars[i].is_ascii_digit() && (i == 0 || !chars[i - 1].is_ascii_digit());
        if starts {
            // The longest run of digits with single spaces or dashes between them.
            let mut j = i;
            let mut digits = String::new();
            let mut last_digit = i;
            while j < chars.len() {
                let c = chars[j];
                if c.is_ascii_digit() {
                    digits.push(c);
                    last_digit = j;
                } else if !(matches!(c, ' ' | '-')
                    && chars.get(j + 1).is_some_and(char::is_ascii_digit)
                    && chars[j - 1].is_ascii_digit())
                {
                    break;
                }
                j += 1;
            }
            if (12..=19).contains(&digits.len()) && crate::skills::luhn(&digits) {
                out.push_str("•••• ");
                out.push_str(&digits[digits.len() - 4..]);
                found = true;
                i = last_digit + 1;
                continue;
            }
            out.extend(&chars[i..=last_digit]);
            i = last_digit + 1;
            continue;
        }
        out.push(chars[i]);
        i += 1;
    }
    found.then_some(out)
}

/// Hides what no model may read, in a look before it is described to one: card numbers anywhere, the value of
/// password fields and of fields named for a security or one-time code, and every value Jagnar typed from the
/// credential store or from the owner's voice (`typed`) wherever it shows. The places of hidden fields are covered on
/// the pictures too. Gives how many parts were hidden.
pub fn hide_secrets(seen: &mut Seen, typed: &[String]) -> usize {
    let squash = |s: &str| -> String { s.chars().filter(|c| !matches!(c, ' ' | '-')).collect() };
    let typed: Vec<String> = typed
        .iter()
        .map(|t| squash(t))
        .filter(|t| !t.is_empty())
        .collect();
    // A typed value as a whole field's value is hidden; a long one (6 or more) is also cut out of any text, so the
    // rest of that text can still be read ("Checked card (hidden), code accepted").
    let clean = |text: &str| -> Option<String> {
        let t = squash(text);
        if t.is_empty() {
            return None;
        }
        if typed.contains(&t) {
            return Some(HIDDEN.into());
        }
        let mut out = text.to_string();
        let mut cut = false;
        for s in typed.iter().filter(|s| s.chars().count() >= 6) {
            while let Some(next) = cut_secret(&out, s) {
                out = next;
                cut = true;
            }
        }
        cut.then_some(out)
    };
    let mut covered: Vec<Rect> = Vec::new();
    for e in &mut seen.elements {
        let mut hid = false;
        let secret_field = e.password || names_a_code(&e.name);
        if !e.value.trim().is_empty() && secret_field {
            e.value = HIDDEN.into();
            hid = true;
        } else if let Some(v) = clean(&e.value) {
            e.value = v;
            hid = true;
        }
        if let Some(v) = mask_cards(&e.value) {
            e.value = v;
            hid = true;
        }
        if let Some(n) = clean(&e.name) {
            e.name = n;
            hid = true;
        }
        if let Some(n) = mask_cards(&e.name) {
            e.name = n;
            hid = true;
        }
        if hid {
            covered.push(e.rect.clone());
        }
    }
    for w in &mut seen.windows {
        if let Some(t) = mask_cards(&w.title) {
            w.title = t;
        }
    }
    if !covered.is_empty() {
        for s in &mut seen.screens {
            if !s.png.is_empty()
                && let Some(png) = cover(&s.png, s, &covered)
            {
                s.png = png;
            }
        }
    }
    covered.len()
}

/// `text` with the first place `secret` shows in it (spaces or dashes allowed between its characters) put as HIDDEN;
/// None when it does not show.
fn cut_secret(text: &str, secret: &str) -> Option<String> {
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let want: Vec<char> = secret.chars().collect();
    for start in 0..chars.len() {
        let (mut i, mut k) = (start, 0);
        while i < chars.len() && k < want.len() {
            if chars[i].1 == want[k] {
                k += 1;
                i += 1;
            } else if k > 0 && matches!(chars[i].1, ' ' | '-') {
                i += 1;
            } else {
                break;
            }
        }
        if k == want.len() {
            let from = chars[start].0;
            let to = chars.get(i).map_or(text.len(), |c| c.0);
            return Some(format!("{}{HIDDEN}{}", &text[..from], &text[to..]));
        }
    }
    None
}

/// The picture (PNG in base64) with the parts' places painted over in grey; None when nothing on it changed.
fn cover(png: &str, screen: &Screen, places: &[Rect]) -> Option<String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD.decode(png).ok()?;
    let mut img = image::load_from_memory(&bytes).ok()?.to_rgb8();
    let (w, h) = (img.width() as i64, img.height() as i64);
    let mut changed = false;
    for r in places {
        let x0 = (((r.x - screen.rect.x) as f64) * screen.scale).floor() as i64;
        let y0 = (((r.y - screen.rect.y) as f64) * screen.scale).floor() as i64;
        let x1 = (((r.x + r.width - screen.rect.x) as f64) * screen.scale).ceil() as i64;
        let y1 = (((r.y + r.height - screen.rect.y) as f64) * screen.scale).ceil() as i64;
        let (x0, y0, x1, y1) = (x0.max(0), y0.max(0), x1.min(w), y1.min(h));
        for y in y0..y1 {
            for x in x0..x1 {
                img.put_pixel(x as u32, y as u32, image::Rgb([128, 128, 128]));
                changed = true;
            }
        }
    }
    if !changed {
        return None;
    }
    let mut out = std::io::Cursor::new(Vec::new());
    img.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(base64::engine::general_purpose::STANDARD.encode(out.into_inner()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn r(width: i32, height: i32) -> Rect {
        Rect {
            x: 0,
            y: 0,
            width,
            height,
        }
    }

    #[test]
    fn roles_have_plain_names() {
        assert_eq!(role_name(50000), "button");
        assert_eq!(role_name(50004), "edit");
        assert_eq!(role_name(50005), "hyperlink");
        assert_eq!(role_name(50040), "app bar");
        assert_eq!(role_name(49999), "other");
        assert_eq!(role_name(50041), "other");
    }

    #[test]
    fn only_parts_a_person_could_read_or_use_are_given() {
        assert!(worth_giving("button", "", "", &r(20, 20)));
        assert!(worth_giving("edit", "", "", &r(100, 20)));
        assert!(!worth_giving("button", "OK", "", &r(0, 20)));
        assert!(!worth_giving("separator", "x", "", &r(100, 2)));
        assert!(!worth_giving("pane", "", "", &r(800, 600)));
        assert!(worth_giving("pane", "Inbox", "", &r(800, 600)));
        assert!(!worth_giving("text", " ", "", &r(10, 10)));
        assert!(worth_giving("text", "Hello", "", &r(10, 10)));
    }

    fn el(window: u64, role: &str, name: &str, x: i32, y: i32) -> Element {
        Element {
            window,
            role: role.into(),
            name: name.into(),
            value: String::new(),
            state: None,
            rect: Rect {
                x,
                y,
                width: 40,
                height: 20,
            },
            enabled: true,
            focused: false,
            password: false,
        }
    }

    fn front(elements: Vec<Element>) -> Seen {
        Seen {
            screens: vec![],
            windows: vec![Window {
                id: 7,
                title: "Mail".into(),
                app: "Mail".into(),
                pid: 1,
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 1000,
                    height: 800,
                },
                focused: true,
                minimized: false,
                maximized: false,
            }],
            elements,
            notes: vec![],
        }
    }

    #[test]
    fn a_long_run_of_rows_is_folded_and_keeps_its_numbers() {
        // A Finder-like recording: 3 buttons, 40 list rows (row 25 focused, row 31 checked), a text, 5 more rows.
        let mut parts = vec![
            el(7, "button", "Back", 10, 10),
            el(7, "button", "Forward", 60, 10),
            el(7, "edit", "Search", 800, 10),
        ];
        for n in 0..40 {
            let mut row = el(7, "list item", &format!("file{n}.txt"), 200, 60 + n * 20);
            row.focused = n == 22;
            if n == 28 {
                row.state = Some("on".into());
            }
            parts.push(row);
        }
        parts.push(el(7, "text", "40 items", 200, 900));
        for n in 0..5 {
            parts.push(el(7, "list item", &format!("tag{n}"), 10, 100 + n * 20));
        }
        let rows = fold_rows(&parts);
        // Buttons and the first FOLD_SHOW rows as they are.
        let listed: Vec<usize> = rows
            .iter()
            .filter_map(|r| match r {
                Row::Part(n) => Some(*n),
                Row::Fold { .. } => None,
            })
            .collect();
        assert_eq!(
            &listed[..3 + FOLD_SHOW],
            &(0..3 + FOLD_SHOW).collect::<Vec<_>>()[..]
        );
        // The focused (number 25) and checked (number 31) rows stay listed between folds.
        assert!(listed.contains(&25) && listed.contains(&31));
        assert_eq!(
            rows.iter()
                .filter(|r| matches!(r, Row::Fold { .. }))
                .count(),
            3
        );
        assert!(rows.contains(&Row::Fold {
            role: "list item".into(),
            rows: 12,
            from: 13,
            to: 24
        }));
        assert!(rows.contains(&Row::Fold {
            role: "list item".into(),
            rows: 11,
            from: 32,
            to: 42
        }));
        // A row and the field inside it fold as one (Finder: each file row is followed by its name field).
        let mut files = Vec::new();
        for n in 0..20 {
            let mut row = el(7, "tree item", &format!("file{n}"), 0, n * 30);
            row.rect.width = 800;
            files.push(row);
            files.push(el(7, "edit", "", 10, n * 30));
        }
        let rows = fold_rows(&files);
        assert_eq!(rows.len(), 2 * FOLD_SHOW + 1);
        assert_eq!(
            rows.last(),
            Some(&Row::Fold {
                role: "tree item".into(),
                rows: 10,
                from: 20,
                to: 39
            })
        );
        // The text and the short run after it are whole.
        assert!(listed.ends_with(&[43, 44, 45, 46, 47, 48]));
        // A short list is never folded, and neither is a long run of text.
        let texts: Vec<Element> = (0..30)
            .map(|n| el(7, "text", &format!("line {n}"), 0, n))
            .collect();
        assert!(fold_rows(&texts).iter().all(|r| matches!(r, Row::Part(_))));
        assert_eq!(fold_rows(&parts[..10]).len(), 10);
    }

    /// Recorded on the Mac (2026-12-19, Finder): a sidebar row and a file row as the walker gives them.
    #[test]
    fn unnamed_rows_take_the_words_inside_them() {
        let sized = |mut e: Element, w: i32, h: i32| {
            e.rect.width = w;
            e.rect.height = h;
            e
        };
        let cell = |x: i32, y: i32| {
            let mut c = sized(el(7, "list item", "", x, y), 150, 22);
            c.focused = true;
            c
        };
        let mut name = el(7, "edit", "", 1010, 286);
        name.value = "STEPS.md".into();
        let parts = vec![
            el(7, "tree", "sidebar", 870, 230),
            sized(el(7, "tree item", "", 870, 234), 160, 22),
            cell(870, 234),
            el(7, "text", "Recents", 900, 236),
            sized(el(7, "image", "clock", 875, 236), 16, 16),
            sized(el(7, "tree item", "", 870, 266), 160, 22),
            cell(870, 266),
            el(7, "text", "Shared", 900, 268),
            sized(el(7, "tree item", "", 1000, 285), 870, 22),
            cell(1000, 285),
            name,
            el(7, "text", "Plain Text", 1500, 286),
            el(7, "text", "7 Dec, 2026 at 12:10 AM", 1700, 286),
            el(7, "button", "Share", 1000, 900),
        ];
        let tidy = tidy_rows(parts);
        let lines: Vec<String> = tidy
            .iter()
            .map(|e| format!("{} {:?} {:?} {}", e.role, e.name, e.value, e.focused))
            .collect();
        assert_eq!(
            lines,
            vec![
                "tree \"sidebar\" \"\" false",
                "tree item \"Recents\" \"\" false",
                "tree item \"Shared\" \"\" false",
                "tree item \"STEPS.md · Plain Text · 7 Dec, 2026 at 12:10 AM\" \"\" false",
                "edit \"\" \"STEPS.md\" false",
                "button \"Share\" \"\" false",
            ]
        );
        // One focused row is a real focus and stays.
        let mut one = el(7, "list item", "Inbox", 0, 0);
        one.focused = true;
        assert!(tidy_rows(vec![one])[0].focused);
    }

    #[test]
    fn the_list_alone_is_enough_only_with_named_parts_in_the_middle() {
        // A form: fields in the middle of the window.
        let form = front(vec![
            el(7, "edit", "Name", 450, 300),
            el(7, "edit", "Email", 450, 350),
            el(7, "button", "Send", 450, 400),
        ]);
        assert!(list_is_enough(&form));
        // A canvas page in a browser: named parts only along the top bar.
        let canvas = front(vec![
            el(7, "button", "Back", 10, 10),
            el(7, "edit", "Address and search bar", 300, 10),
            el(7, "tab item", "Drawing", 100, 0),
            el(7, "image", "canvas", 450, 380),
        ]);
        assert!(!list_is_enough(&canvas));
        // Too few named parts, unnamed ones, or parts of another window do not count.
        let few = front(vec![
            el(7, "button", "OK", 450, 400),
            el(7, "button", "", 500, 400),
            el(7, "group", "Main", 450, 380),
            el(9, "button", "Other", 450, 400),
        ]);
        assert!(!list_is_enough(&few));
        assert!(!list_is_enough(&front(vec![])));
    }

    #[test]
    fn long_text_is_clipped_on_a_character() {
        let long = "ä".repeat(MAX_TEXT + 5);
        let c = clip(&long);
        assert!(c.ends_with("..."));
        assert_eq!(c.chars().count(), MAX_TEXT + 3);
        assert_eq!(clip("  short  "), "short");
        assert_eq!(clip(" Save"), "Save");
        assert_eq!(clip(""), "");
    }

    #[test]
    fn a_look_asks_for_model_sized_pictures_by_default() {
        let l: Look = serde_json::from_value(serde_json::json!({})).unwrap();
        assert_eq!(l.max_side, PICTURE_FULL_SIDE);
        let l: Look =
            serde_json::from_value(serde_json::json!({"maxSide": 0, "windowsDeep": 1})).unwrap();
        assert_eq!((l.max_side, l.windows_deep, l.max_elements), (0, 1, 600));
    }

    #[test]
    fn glance_and_full_pictures_keep_the_aspect_and_never_grow() {
        // Full: the longest side at the cap.
        assert_eq!(fit_size(2560, 1440, PICTURE_FULL_SIDE), (1568, 882, 0.6125));
        // Glance: much smaller, same aspect.
        let (w, h, scale) = fit_size(3024, 1964, PICTURE_GLANCE_SIDE);
        assert_eq!((w, h), (900, 585));
        assert!((scale - 900.0 / 3024.0).abs() < 1e-9);
        assert_eq!(fit_size(1440, 2560, PICTURE_GLANCE_SIDE).1, 900);
        // Small screens are untouched.
        assert_eq!(fit_size(800, 600, PICTURE_GLANCE_SIDE), (800, 600, 1.0));
        assert_eq!(fit_size(1280, 720, PICTURE_FULL_SIDE), (1280, 720, 1.0));
    }

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn two_screens() -> Seen {
        let screen = |index, primary, x, scale| Screen {
            index,
            primary,
            rect: rect(x, 0, 1000, 600),
            scale,
            png: String::new(),
        };
        let window = |id, title: &str, r: Rect| Window {
            id,
            title: title.into(),
            app: "app".into(),
            pid: 1,
            rect: r,
            focused: false,
            minimized: false,
            maximized: false,
        };
        let part = |name: &str, r: Rect| Element {
            window: 1,
            role: "button".into(),
            name: name.into(),
            value: String::new(),
            state: None,
            rect: r,
            enabled: true,
            focused: false,
            password: false,
        };
        Seen {
            screens: vec![screen(0, true, 0, 1.0), screen(1, false, 1000, 1.0)],
            windows: vec![
                // Mostly on screen 1: 900 wide, 100 of it on screen 0.
                window(1, "Shop - Browser", rect(900, 50, 800, 400)),
                window(2, "Notes", rect(50, 50, 300, 200)),
            ],
            elements: vec![
                part("Save", rect(10, 10, 60, 30)),
                part("Send", rect(1200, 300, 80, 30)),
            ],
            notes: vec![],
        }
    }

    #[test]
    fn a_part_box_has_a_margin_and_stops_at_the_screen_edges() {
        let screen = rect(0, 0, 1000, 600);
        assert_eq!(
            part_box(&rect(300, 200, 100, 50), &screen),
            Some(rect(260, 160, 180, 130))
        );
        // Near the top left corner: cut at 0.
        assert_eq!(
            part_box(&rect(10, 10, 60, 30), &screen),
            Some(rect(0, 0, 110, 80))
        );
        // Near the bottom right corner: cut at the far edge.
        assert_eq!(
            part_box(&rect(950, 580, 40, 15), &screen),
            Some(rect(910, 540, 90, 60))
        );
        assert_eq!(part_box(&rect(2000, 2000, 10, 10), &screen), None);
    }

    #[test]
    fn a_window_target_takes_the_screen_it_is_mostly_on() {
        let s = two_screens();
        let (index, bx, what) = crop_box(&s, None, &Target::Window("browser".into())).unwrap();
        assert_eq!(index, 1);
        // Only the part on screen 1.
        assert_eq!(bx, rect(1000, 50, 700, 400));
        assert!(what.contains("Shop - Browser") && what.contains("screen 1"));
        let (index, bx, _) = crop_box(&s, None, &Target::Window("notes".into())).unwrap();
        assert_eq!((index, bx), (0, rect(50, 50, 300, 200)));
        assert!(crop_box(&s, None, &Target::Window("nothing".into())).is_err());
    }

    #[test]
    fn part_region_and_screen_targets_find_their_box() {
        let s = two_screens();
        let (index, bx, _) = crop_box(&s, Some(&s), &Target::Part(1)).unwrap();
        assert_eq!((index, bx), (1, rect(1160, 260, 160, 110)));
        let (index, _, _) = crop_box(&s, None, &Target::PartNamed("save".into())).unwrap();
        assert_eq!(index, 0);
        assert!(crop_box(&s, Some(&s), &Target::Part(9)).is_err());
        let (index, bx, _) = crop_box(&s, None, &Target::Screen(1)).unwrap();
        assert_eq!((index, bx), (1, rect(1000, 0, 1000, 600)));
        // A region is in the last look's picture: at half size, 100,50 is the screen point 200,100 of screen 0.
        let mut last = two_screens();
        last.screens[0].scale = 0.5;
        let target = Target::Region {
            screen: 0,
            rect: rect(100, 50, 200, 100),
        };
        let (index, bx, _) = crop_box(&s, Some(&last), &target).unwrap();
        assert_eq!((index, bx), (0, rect(200, 100, 400, 200)));
    }

    #[test]
    fn the_target_input_is_read() {
        use serde_json::json;
        assert_eq!(Target::from_arg(&json!({})).unwrap(), None);
        assert_eq!(
            Target::from_arg(&json!({"target": {"part": 3}})).unwrap(),
            Some(Target::Part(3))
        );
        assert_eq!(
            Target::from_arg(&json!({"target": {"part": "Send"}})).unwrap(),
            Some(Target::PartNamed("Send".into()))
        );
        assert_eq!(
            Target::from_arg(&json!({"target": {"window": "Notes"}})).unwrap(),
            Some(Target::Window("Notes".into()))
        );
        assert_eq!(
            Target::from_arg(&json!({"target": {"screen": 1}})).unwrap(),
            Some(Target::Screen(1))
        );
        let t =
            json!({"target": {"region": {"screen": 1, "x": 5, "y": 6, "width": 7, "height": 8}}});
        assert_eq!(
            Target::from_arg(&t).unwrap(),
            Some(Target::Region {
                screen: 1,
                rect: rect(5, 6, 7, 8)
            })
        );
        assert!(Target::from_arg(&json!({"target": {"foo": 1}})).is_err());
        assert!(Target::from_arg(&json!({"target": {"region": {"x": 1}}})).is_err());
    }

    fn png_of(width: u32, height: u32) -> String {
        use base64::Engine;
        let img = image::RgbImage::from_fn(width, height, |x, y| {
            image::Rgb([(x % 256) as u8, (y % 256) as u8, 7])
        });
        let mut out = Vec::new();
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        base64::engine::general_purpose::STANDARD.encode(out)
    }

    /// A grey picture of the given size with the boxes (x, y, w, h) painted white.
    fn grey_png(width: u32, height: u32, white: &[(u32, u32, u32, u32)]) -> String {
        use base64::Engine;
        let img = image::GrayImage::from_fn(width, height, |x, y| {
            let on = white
                .iter()
                .any(|&(bx, by, bw, bh)| x >= bx && y >= by && x < bx + bw && y < by + bh);
            image::Luma([if on { 250 } else { 40 }])
        });
        let mut out = Vec::new();
        image::DynamicImage::ImageLuma8(img)
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .unwrap();
        base64::engine::general_purpose::STANDARD.encode(out)
    }

    fn pictured(png: String) -> Screen {
        Screen {
            index: 0,
            primary: true,
            rect: rect(0, 0, 1600, 900),
            scale: 1.0,
            png,
        }
    }

    #[test]
    fn two_equal_frames_are_no_change_and_send_no_picture() {
        let mut refs = std::collections::HashMap::new();
        let png = grey_png(1600, 900, &[(100, 100, 50, 50)]);
        let (whole, seeing) = watch_screen(
            &mut refs,
            "all:0",
            pictured(png.clone()),
            false,
            900,
            "10:00:00",
        )
        .unwrap();
        assert_eq!(seeing, Seeing::Whole);
        assert!(!whole.png.is_empty());
        let (same, seeing) = watch_screen(
            &mut refs,
            "all:0",
            pictured(png.clone()),
            false,
            900,
            "10:00:05",
        )
        .unwrap();
        assert_eq!(
            seeing,
            Seeing::Same {
                since: "10:00:00".into()
            }
        );
        assert!(same.png.is_empty());
        assert_eq!(same.rect, rect(0, 0, 1600, 900));
        let note = change_note(0, &seeing, &same).unwrap();
        assert!(note.contains("No change since 10:00:00"), "{note}");
        // `fresh` always gives the whole picture.
        let (again, seeing) =
            watch_screen(&mut refs, "all:0", pictured(png), true, 900, "10:00:09").unwrap();
        assert_eq!(seeing, Seeing::Whole);
        assert!(!again.png.is_empty());
    }

    #[test]
    fn a_changed_corner_sends_only_that_box_and_maps_back() {
        let mut refs = std::collections::HashMap::new();
        let before = grey_png(1600, 900, &[]);
        watch_screen(&mut refs, "all:0", pictured(before), false, 900, "10:00:00").unwrap();
        // A 100 x 60 patch in the bottom right corner.
        let after = grey_png(1600, 900, &[(1450, 820, 100, 60)]);
        let (one, seeing) =
            watch_screen(&mut refs, "all:0", pictured(after), false, 900, "10:00:07").unwrap();
        assert_eq!(
            seeing,
            Seeing::Box {
                since: "10:00:00".into()
            }
        );
        assert!(!one.png.is_empty());
        // The box holds the patch with a margin, is clamped to the screen and is far smaller than the screen.
        let r = &one.rect;
        assert!(
            r.x <= 1450 && r.y <= 820 && r.x + r.width >= 1550 && r.y + r.height >= 880,
            "{r:?}"
        );
        assert!(
            r.x + r.width <= 1600 && r.y + r.height <= 900 && r.x > 1000 && r.y > 600,
            "{r:?}"
        );
        let note = change_note(0, &seeing, &one).unwrap();
        assert!(
            note.contains("only the changed box") || note.contains("Only the changed box"),
            "{note}"
        );
        assert!(
            note.contains("the rest is the same as at 10:00:00"),
            "{note}"
        );
        // A place in the box's picture is the screen point it covers.
        let seen = Seen {
            screens: vec![one.clone()],
            windows: vec![],
            elements: vec![],
            notes: vec![],
        };
        let (x, y) = crate::screen_loop::to_real(&seen, 0, 10.0, 20.0).unwrap();
        assert_eq!(
            (x, y),
            (
                r.x + (10.0 / one.scale).round() as i32,
                r.y + (20.0 / one.scale).round() as i32
            )
        );
        // The next unchanged look is "no change since" the time of the box look, placed in the box.
        let after2 = grey_png(1600, 900, &[(1450, 820, 100, 60)]);
        let (same, seeing) =
            watch_screen(&mut refs, "all:0", pictured(after2), false, 900, "10:00:12").unwrap();
        assert_eq!(
            seeing,
            Seeing::Same {
                since: "10:00:07".into()
            }
        );
        assert_eq!(same.rect, one.rect);
    }

    #[test]
    fn a_big_change_sends_the_whole_picture() {
        let mut refs = std::collections::HashMap::new();
        watch_screen(
            &mut refs,
            "all:0",
            pictured(grey_png(1600, 900, &[])),
            false,
            900,
            "10:00:00",
        )
        .unwrap();
        let after = grey_png(1600, 900, &[(0, 0, 1200, 800)]);
        let (whole, seeing) =
            watch_screen(&mut refs, "all:0", pictured(after), false, 900, "10:00:03").unwrap();
        assert_eq!(seeing, Seeing::Whole);
        assert_eq!(whole.rect, rect(0, 0, 1600, 900));
        assert!(!whole.png.is_empty());
        // A look without a picture is never compared.
        let mut none = pictured(String::new());
        none.scale = 0.5;
        let (out, seeing) = watch_screen(&mut refs, "all:0", none, false, 0, "10:00:04").unwrap();
        assert_eq!((seeing, out.png.is_empty()), (Seeing::Whole, true));
    }

    struct FakeScreen {
        looks: Vec<Seen>,
        calls: usize,
        clock: u64,
        slept: u64,
    }

    impl Watch for FakeScreen {
        fn look(&mut self) -> Result<Seen, String> {
            let i = self.calls.min(self.looks.len() - 1);
            self.calls += 1;
            Ok(self.looks[i].clone())
        }
        fn now_ms(&mut self) -> u64 {
            self.clock
        }
        fn sleep_ms(&mut self, ms: u64) {
            self.clock += ms;
            self.slept += ms;
        }
    }

    fn seen_with(parts: &[(&str, &str)]) -> Seen {
        let mut s = two_screens();
        s.elements = parts
            .iter()
            .map(|(name, value)| Element {
                window: 1,
                role: "text".into(),
                name: (*name).into(),
                value: (*value).into(),
                state: None,
                rect: rect(0, 0, 10, 10),
                enabled: true,
                focused: false,
                password: false,
            })
            .collect();
        s
    }

    #[test]
    fn a_wait_ends_when_the_text_shows() {
        let mut fake = FakeScreen {
            looks: vec![
                seen_with(&[("Saving", "")]),
                seen_with(&[("Saving", "")]),
                seen_with(&[("Status", "Saved ok")]),
            ],
            calls: 0,
            clock: 0,
            slept: 0,
        };
        let until = Until {
            text_shows: Some("saved".into()),
            ..Default::default()
        };
        let end = wait_for(&mut fake, &until, 20.0).unwrap();
        assert!(end.met, "{}", end.what);
        assert_eq!(end.after_ms, 1000);
        assert!(
            end.what.contains("\"saved\" showed after 1.0 s"),
            "{}",
            end.what
        );
        assert_eq!(fake.calls, 3);
        // The same wait for a text that goes.
        let mut fake = FakeScreen {
            looks: vec![seen_with(&[("Loading", "")]), seen_with(&[])],
            calls: 0,
            clock: 0,
            slept: 0,
        };
        let until = Until {
            text_gone: Some("Loading".into()),
            ..Default::default()
        };
        let end = wait_for(&mut fake, &until, 20.0).unwrap();
        assert!(
            end.met && end.what.contains("went after 0.5 s"),
            "{}",
            end.what
        );
    }

    #[test]
    fn a_wait_ends_at_its_time_limit_with_a_fake_clock() {
        let mut fake = FakeScreen {
            looks: vec![seen_with(&[("Busy", "")])],
            calls: 0,
            clock: 1_000_000,
            slept: 0,
        };
        let until = Until {
            text_shows: Some("Done".into()),
            ..Default::default()
        };
        let end = wait_for(&mut fake, &until, 5.0).unwrap();
        assert!(!end.met);
        assert!(end.what.contains("Nothing happened in 5 s"), "{}", end.what);
        assert_eq!((end.after_ms, fake.slept), (5000, 5000));
        // The limit is held to 120 s.
        let mut fake = FakeScreen {
            looks: vec![seen_with(&[])],
            calls: 0,
            clock: 0,
            slept: 0,
        };
        let end = wait_for(&mut fake, &until, 9999.0).unwrap();
        assert_eq!(end.after_ms, 120_000);
    }

    #[test]
    fn a_wait_sees_a_part_change_and_a_new_window() {
        let mut fake = FakeScreen {
            looks: vec![
                seen_with(&[("Progress", "10%")]),
                seen_with(&[("Progress", "40%")]),
            ],
            calls: 0,
            clock: 0,
            slept: 0,
        };
        let until = Until {
            part_changes: Some(PartRef {
                role: None,
                name: "progress".into(),
            }),
            ..Default::default()
        };
        let end = wait_for(&mut fake, &until, 20.0).unwrap();
        assert!(
            end.met && end.what.contains("changed after 0.5 s"),
            "{}",
            end.what
        );
        let mut opened = seen_with(&[]);
        opened.windows.push(Window {
            id: 99,
            title: "Save As".into(),
            app: "app".into(),
            pid: 1,
            rect: rect(0, 0, 10, 10),
            focused: true,
            minimized: false,
            maximized: false,
        });
        let mut fake = FakeScreen {
            looks: vec![seen_with(&[]), opened],
            calls: 0,
            clock: 0,
            slept: 0,
        };
        let until = Until {
            window_opens: Some("save as".into()),
            ..Default::default()
        };
        let end = wait_for(&mut fake, &until, 20.0).unwrap();
        assert!(
            end.met && end.what.contains("opened after 0.5 s"),
            "{}",
            end.what
        );
    }

    #[test]
    fn a_place_in_a_crop_maps_back_to_the_right_screen_point() {
        // Screen 1 (x 1000..2000) pictured at its own size; cut a 400x300 box at 1100,100.
        let mut s = two_screens();
        s.screens[1].png = png_of(1000, 600);
        let bx = rect(1100, 100, 400, 300);
        let one = crop_screen(&s.screens[1], &bx, PICTURE_GLANCE_SIDE).unwrap();
        assert_eq!(
            (one.index, one.rect.clone(), one.scale),
            (1, bx.clone(), 1.0)
        );
        s.screens = vec![one];
        // Picture 50,20 of the crop is the screen point 1150,120.
        assert_eq!(
            crate::screen_loop::to_real(&s, 1, 50.0, 20.0).unwrap(),
            (1150, 120)
        );
        assert_eq!(
            crate::screen_loop::to_picture(&s, 1150, 120),
            Some((1, 50, 20))
        );
        assert!(crate::screen_loop::to_real(&s, 1, 450.0, 20.0).is_err());
        // A click at a place in the crop becomes that screen point.
        let act = serde_json::json!({"act": "click", "screen": 1, "x": 50, "y": 20});
        let real = crate::screen_loop::real_act(&act, &s, false).unwrap();
        assert_eq!(
            (real["x"].as_i64(), real["y"].as_i64()),
            (Some(1150), Some(120))
        );
    }

    #[test]
    fn a_big_crop_is_scaled_to_the_cap_and_still_maps_back() {
        let mut src = two_screens().screens[0].clone();
        src.rect = rect(0, 0, 2000, 1000);
        src.png = png_of(2000, 1000);
        let bx = rect(200, 100, 1600, 800);
        let one = crop_screen(&src, &bx, PICTURE_GLANCE_SIDE).unwrap();
        assert!((one.scale - 900.0 / 1600.0).abs() < 1e-9);
        let seen = Seen {
            screens: vec![one],
            windows: vec![],
            elements: vec![],
            notes: vec![],
        };
        // Picture 450,225 is half way into the box: screen point 1000,500.
        assert_eq!(
            crate::screen_loop::to_real(&seen, 0, 450.0, 225.0).unwrap(),
            (1000, 500)
        );
        // No picture: the box alone, at scale 1.
        let mut none = src.clone();
        none.png.clear();
        let one = crop_screen(&none, &bx, 0).unwrap();
        assert_eq!((one.scale, one.png.is_empty()), (1.0, true));
    }

    #[test]
    fn the_picture_input_picks_the_size() {
        use serde_json::json;
        assert_eq!(PictureSize::from_arg(&json!({})), PictureSize::Glance);
        assert_eq!(
            PictureSize::from_arg(&json!({"picture": "odd"})),
            PictureSize::Glance
        );
        assert_eq!(
            PictureSize::from_arg(&json!({"picture": "none"})).max_side(),
            0
        );
        assert_eq!(
            PictureSize::from_arg(&json!({"picture": "glance"})).max_side(),
            900
        );
        assert_eq!(
            PictureSize::from_arg(&json!({"picture": "full"})).max_side(),
            1568
        );
    }

    #[cfg(all(windows, feature = "desktop"))]
    #[test]
    fn pictures_fit_the_longest_side_and_never_grow() {
        assert_eq!(imp::fit(2560, 1440, 1568), (1568, 882, 0.6125));
        assert_eq!(imp::fit(1440, 2560, 1568).0, 882);
        assert_eq!(imp::fit(1280, 720, 1568), (1280, 720, 1.0));
    }

    /// A real look at this computer's screen, written to the system's temp folder.
    /// cargo test --lib screen::live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live() {
        let started = std::time::Instant::now();
        let seen = see(&Look::default()).unwrap();
        println!("look took {:?}", started.elapsed());
        for s in &seen.screens {
            let path = std::env::temp_dir().join(format!("jagnar-see-{}.png", s.index));
            use base64::Engine;
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(&s.png)
                .unwrap();
            std::fs::write(&path, &bytes).unwrap();
            println!(
                "screen {} {:?} primary={} scale={} -> {} ({} KB)",
                s.index,
                s.rect,
                s.primary,
                s.scale,
                path.display(),
                bytes.len() / 1024
            );
        }
        for w in seen.windows.iter().take(12) {
            println!(
                "window {} [{}] {:?} focused={} min={}",
                w.title, w.app, w.rect, w.focused, w.minimized
            );
        }
        println!("{} parts; first 40:", seen.elements.len());
        for e in seen.elements.iter().take(40) {
            println!(
                "  {} '{}' '{}' {:?} {:?}",
                e.role, e.name, e.value, e.state, e.rect
            );
        }
        println!("notes: {:?}", seen.notes);
        assert!(!seen.screens.is_empty());
    }

    // PLAN-VOICE-HANDS step 6: what no model may read is hidden in the look and covered on the picture.
    #[test]
    fn secrets_are_hidden_before_a_model_reads_the_look() {
        assert_eq!(
            mask_cards("Pay with 4111 1111 1111 1111 now").as_deref(),
            Some("Pay with •••• 1111 now")
        );
        assert_eq!(
            mask_cards("4242-4242-4242-4242").as_deref(),
            Some("•••• 4242")
        );
        // Not a card: fails the Luhn check, too short, or a phone number.
        assert_eq!(mask_cards("Order 1234567890123456"), None);
        assert_eq!(mask_cards("Total 49.99, ref 12345"), None);
        assert_eq!(mask_cards("+1 555 123 4567"), None);

        let el = |name: &str, value: &str, password: bool| Element {
            window: 1,
            role: "edit".into(),
            name: name.into(),
            value: value.into(),
            state: None,
            rect: Rect {
                x: 10,
                y: 10,
                width: 20,
                height: 10,
            },
            enabled: true,
            focused: false,
            password,
        };
        // A 40x30 grey-free picture: white.
        let png = {
            use base64::Engine;
            let img = image::RgbImage::from_pixel(40, 30, image::Rgb([255, 255, 255]));
            let mut out = std::io::Cursor::new(Vec::new());
            img.write_to(&mut out, image::ImageFormat::Png).unwrap();
            base64::engine::general_purpose::STANDARD.encode(out.into_inner())
        };
        let mut seen = Seen {
            screens: vec![Screen {
                index: 0,
                primary: true,
                rect: Rect {
                    x: 0,
                    y: 0,
                    width: 40,
                    height: 30,
                },
                scale: 1.0,
                png: png.clone(),
            }],
            windows: vec![],
            elements: vec![
                el("Card number", "4111 1111 1111 1111", false),
                el("Password", "hunter22", true),
                el("CVC", "123", false),
                el("Verification code", "482913", false),
                el("Notes", "the code 482-913 came by text", false),
                el("Quantity", "123", false),
                el("Name on card", "Test Customer", false),
            ],
            notes: vec![],
        };
        let n = hide_secrets(&mut seen, &["482913".into()]);
        let values: Vec<&str> = seen.elements.iter().map(|e| e.value.as_str()).collect();
        assert_eq!(
            values,
            [
                "•••• 1111",
                HIDDEN,
                HIDDEN,
                HIDDEN,
                "the code (hidden) came by text",
                "123",
                "Test Customer"
            ]
        );
        assert_eq!(n, 5);
        // The hidden parts' place is grey on the picture now.
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(&seen.screens[0].png)
            .unwrap();
        let img = image::load_from_memory(&bytes).unwrap().to_rgb8();
        assert_eq!(img.get_pixel(15, 15), &image::Rgb([128, 128, 128]));
        assert_eq!(img.get_pixel(35, 25), &image::Rgb([255, 255, 255]));
    }
}
