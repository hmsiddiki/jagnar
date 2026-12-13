//! Step 76: text read from every picture a look sends. Each picture `screen_look` returns (a glance, a crop or a
//! changed box) is read by the system's own text reader, and each line it reads becomes a part (role "text", the
//! words as its name, its box in screen points) after the accessibility parts, so pages with few or no labels (a web
//! canvas, a remote desktop, a game) still get parts `screen_act` can click by number. A line that only repeats a part
//! already given (its box overlaps the part's and the words match its name or value) is left out.
//!
//! Engines: macOS Vision (VNRecognizeTextRequest, part of the system), Windows.Media.Ocr (part of the system), and on
//! Linux the `tesseract` command when it is installed (else no text is read and the look says so once). Reading has a
//! time limit: a reader that fails or is slow leaves the look without the text, with one line saying so.

use crate::screen::{Element, Rect, Screen, Seen, overlap};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// One line read in a picture: its words and its box in that picture's pixels.
#[derive(Debug, Clone, PartialEq)]
pub struct Line {
    pub text: String,
    pub rect: Rect,
}

/// A text reader: the lines of a PNG picture, with their boxes in its pixels.
pub trait Engine: Send + Sync {
    fn read(&self, png: &[u8]) -> Result<Vec<Line>, String>;
}

/// Said once in a session when a picture is sent and this machine has no text reader.
pub const NO_ENGINE: &str =
    "No text reading on this machine: install tesseract to read text in pictures.";

/// How long reading all the pictures of one look may take before the look goes on without the text.
pub const READ_BUDGET: Duration = Duration::from_secs(3);

/// The most lines read from one look that become parts (a page full of text is not wanted as hundreds of parts).
pub const MAX_READ: usize = 150;

/// The system's text reader on this machine, if any.
pub fn system_engine() -> Option<Arc<dyn Engine>> {
    #[cfg(all(target_os = "macos", feature = "desktop"))]
    {
        return Some(Arc::new(vision::Vision));
    }
    #[cfg(all(windows, feature = "desktop"))]
    {
        return Some(Arc::new(winocr::WinOcr));
    }
    #[allow(unreachable_code)]
    {
        Tesseract::find().map(|t| Arc::new(t) as Arc<dyn Engine>)
    }
}

/// Reads the pictures of looks for one session (one chat): finds the engine on first use and says "no engine" once.
pub struct Reader {
    /// `None` until first used; then the engine found (or none).
    engine: Option<Option<Arc<dyn Engine>>>,
    told_missing: bool,
    budget: Duration,
}

impl Default for Reader {
    fn default() -> Self {
        Self {
            engine: None,
            told_missing: false,
            budget: READ_BUDGET,
        }
    }
}

impl Reader {
    /// A reader with this engine (tests give a fake; `None` = no engine on this machine).
    pub fn with_engine(engine: Option<Arc<dyn Engine>>, budget: Duration) -> Self {
        Self {
            engine: Some(engine),
            told_missing: false,
            budget,
        }
    }

    /// Reads the text of every picture in `seen` (screens with no picture are skipped): each line as a part in
    /// screen points, with the index of the screen it was read on, and a note for the look when reading failed, was
    /// too slow, or (once a session) when there is no engine. Nothing is read and nothing said when no picture is sent.
    pub fn read(&mut self, seen: &Seen) -> (Vec<(usize, Element)>, Option<String>) {
        let pictures: Vec<&Screen> = seen.screens.iter().filter(|s| !s.png.is_empty()).collect();
        if pictures.is_empty() {
            return (Vec::new(), None);
        }
        let engine = self.engine.get_or_insert_with(system_engine).clone();
        let Some(engine) = engine else {
            if self.told_missing {
                return (Vec::new(), None);
            }
            self.told_missing = true;
            return (Vec::new(), Some(NO_ENGINE.to_string()));
        };
        let start = Instant::now();
        let mut out = Vec::new();
        for s in pictures {
            let left = self.budget.saturating_sub(start.elapsed());
            let lines = if left.is_zero() {
                Err("it took too long".to_string())
            } else {
                decode(&s.png).and_then(|png| read_in_time(&engine, png, left))
            };
            match lines {
                Ok(lines) => {
                    out.extend(lines.iter().map(|l| (s.index, part_of(seen, s, l))));
                }
                Err(e) => {
                    return (
                        Vec::new(),
                        Some(format!(
                            "The text in the pictures could not be read this time ({e}); the look goes on without it."
                        )),
                    );
                }
            }
        }
        (out, None)
    }
}

fn decode(b64: &str) -> Result<Vec<u8>, String> {
    use base64::Engine as _;
    base64::engine::general_purpose::STANDARD
        .decode(b64)
        .map_err(|e| e.to_string())
}

/// Runs the engine on a thread of its own and waits at most `limit` (a slow reader is left to finish alone).
fn read_in_time(
    engine: &Arc<dyn Engine>,
    png: Vec<u8>,
    limit: Duration,
) -> Result<Vec<Line>, String> {
    let (tx, rx) = std::sync::mpsc::channel();
    let engine = engine.clone();
    std::thread::Builder::new()
        .name("screen-ocr".into())
        .spawn(move || {
            let _ = tx.send(engine.read(&png));
        })
        .map_err(|e| e.to_string())?;
    match rx.recv_timeout(limit) {
        Ok(r) => r,
        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => Err("it took too long".into()),
        Err(_) => Err("the reader stopped".into()),
    }
}

/// A box in a screen's picture (`s` is the picture: its rect is the area pictured, its scale picture pixels per
/// screen point) as a box in screen points.
pub fn to_screen(s: &Screen, r: &Rect) -> Rect {
    let sc = if s.scale > 0.0 { s.scale } else { 1.0 };
    let x0 = s.rect.x + (f64::from(r.x) / sc).round() as i32;
    let y0 = s.rect.y + (f64::from(r.y) / sc).round() as i32;
    let x1 = s.rect.x + (f64::from(r.x + r.width) / sc).round() as i32;
    let y1 = s.rect.y + (f64::from(r.y + r.height) / sc).round() as i32;
    Rect {
        x: x0,
        y: y0,
        width: (x1 - x0).max(1),
        height: (y1 - y0).max(1),
    }
}

/// A read line as a part: role "text", the words as its name, its box in screen points, in the front window it is in.
fn part_of(seen: &Seen, s: &Screen, l: &Line) -> Element {
    let rect = to_screen(s, &l.rect);
    let (cx, cy) = (rect.x + rect.width / 2, rect.y + rect.height / 2);
    let window = seen
        .windows
        .iter()
        .filter(|w| !w.minimized)
        .find(|w| {
            cx >= w.rect.x
                && cy >= w.rect.y
                && cx < w.rect.x + w.rect.width
                && cy < w.rect.y + w.rect.height
        })
        .map(|w| w.id)
        .unwrap_or(0);
    Element {
        window,
        role: "text".into(),
        name: crate::screen::clip(&l.text),
        value: String::new(),
        state: None,
        rect,
        enabled: true,
        focused: false,
        password: false,
    }
}

/// The read parts kept from an earlier look of a screen that are still right: those whose middle is on the screen
/// (`full`) and, when only a changed box was read again (`sent`), outside that box.
pub fn carry(old: &[Element], full: &Rect, sent: Option<&Rect>) -> Vec<Element> {
    let inside = |r: &Rect, e: &Element| {
        let (cx, cy) = (e.rect.x + e.rect.width / 2, e.rect.y + e.rect.height / 2);
        cx >= r.x && cy >= r.y && cx < r.x + r.width && cy < r.y + r.height
    };
    old.iter()
        .filter(|e| inside(full, e) && !sent.is_some_and(|b| inside(b, e)))
        .cloned()
        .collect()
}

fn words(s: &str) -> String {
    s.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Whether a read line only repeats a part already given: their boxes overlap and the words match the part's name or
/// value (case-insensitive, one contained in the other). A line over a password field is never kept.
fn repeats(part: &Element, line: &Element) -> bool {
    if overlap(&part.rect, &line.rect).is_none() {
        return false;
    }
    if part.password {
        return true;
    }
    let read = words(&line.name);
    if read.is_empty() {
        return true;
    }
    [&part.name, &part.value].iter().any(|t| {
        let t = words(t);
        !t.is_empty() && (t.contains(&read) || read.contains(&t))
    })
}

/// Adds the read lines as parts after the parts already in `seen` (so their numbers do not move), leaving out lines
/// that repeat a part and anything past `MAX_READ`. Returns the number of the first read part, if any was added.
pub fn merge(seen: &mut Seen, read: Vec<Element>) -> Option<usize> {
    let first = seen.elements.len();
    let kept: Vec<Element> = read
        .into_iter()
        .filter(|l| {
            !l.name.trim().is_empty() && !seen.elements[..first].iter().any(|p| repeats(p, l))
        })
        .take(MAX_READ)
        .collect();
    if kept.is_empty() {
        return None;
    }
    seen.elements.extend(kept);
    Some(first)
}

// ---- Linux (and any other system): the tesseract command ----

/// The `tesseract` command, when installed.
pub struct Tesseract {
    program: std::path::PathBuf,
}

impl Tesseract {
    /// The command if it answers `--version`.
    pub fn find() -> Option<Self> {
        let ok = std::process::Command::new("tesseract")
            .arg("--version")
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .status()
            .is_ok_and(|s| s.success());
        ok.then(|| Self {
            program: "tesseract".into(),
        })
    }
}

impl Engine for Tesseract {
    fn read(&self, png: &[u8]) -> Result<Vec<Line>, String> {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
        let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let base = std::env::temp_dir().join(format!("jagnar-ocr-{}-{n}", std::process::id()));
        let input = base.with_extension("png");
        let output = base.with_extension("tsv");
        std::fs::write(&input, png).map_err(|e| e.to_string())?;
        let result = (|| {
            // Writes <base>.tsv; sparse text mode finds scattered labels as well as lines.
            let mut child = std::process::Command::new(&self.program)
                .arg(&input)
                .arg(&base)
                .args(["--psm", "11", "tsv"])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
                .map_err(|e| e.to_string())?;
            let start = Instant::now();
            loop {
                if let Some(st) = child.try_wait().map_err(|e| e.to_string())? {
                    if !st.success() {
                        return Err(format!("tesseract ended with {st}"));
                    }
                    break;
                }
                if start.elapsed() > Duration::from_secs(10) {
                    let _ = child.kill();
                    let _ = child.wait();
                    return Err("tesseract took too long".into());
                }
                std::thread::sleep(Duration::from_millis(20));
            }
            let tsv = std::fs::read_to_string(&output).map_err(|e| e.to_string())?;
            Ok(parse_tsv(&tsv))
        })();
        let _ = std::fs::remove_file(&input);
        let _ = std::fs::remove_file(&output);
        result
    }
}

/// Words below this confidence (0-100) are left out of tesseract's lines (mostly noise read in pictures and lines).
const MIN_WORD_CONF: f64 = 30.0;

/// Tesseract's TSV (level, page, block, paragraph, line, word, left, top, width, height, conf, text) as lines: the
/// words of each line joined by spaces, their boxes joined into one, in reading order.
pub fn parse_tsv(tsv: &str) -> Vec<Line> {
    let mut lines: Vec<((u32, u32, u32, u32), Line)> = Vec::new();
    for row in tsv.lines().skip(1) {
        let f: Vec<&str> = row.split('\t').collect();
        if f.len() < 12 || f[0].trim() != "5" {
            continue;
        }
        let num = |i: usize| f[i].trim().parse::<i64>().unwrap_or(0);
        let conf = f[10].trim().parse::<f64>().unwrap_or(-1.0);
        let text = f[11..].join("\t");
        let text = text.trim();
        if text.is_empty() || conf < MIN_WORD_CONF {
            continue;
        }
        let key = (num(1) as u32, num(2) as u32, num(3) as u32, num(4) as u32);
        let r = Rect {
            x: num(6) as i32,
            y: num(7) as i32,
            width: num(8) as i32,
            height: num(9) as i32,
        };
        match lines.iter_mut().find(|(k, _)| *k == key) {
            Some((_, l)) => {
                let x0 = l.rect.x.min(r.x);
                let y0 = l.rect.y.min(r.y);
                let x1 = (l.rect.x + l.rect.width).max(r.x + r.width);
                let y1 = (l.rect.y + l.rect.height).max(r.y + r.height);
                l.rect = Rect {
                    x: x0,
                    y: y0,
                    width: x1 - x0,
                    height: y1 - y0,
                };
                l.text.push(' ');
                l.text.push_str(text);
            }
            None => lines.push((
                key,
                Line {
                    text: text.to_string(),
                    rect: r,
                },
            )),
        }
    }
    lines.into_iter().map(|(_, l)| l).collect()
}

// ---- macOS: Vision ----

#[cfg(all(target_os = "macos", feature = "desktop"))]
mod vision {
    use super::{Engine, Line};
    use crate::screen::Rect;
    use objc2::encode::{Encode, Encoding};
    use objc2::msg_send;
    use objc2::rc::{Allocated, Retained, autoreleasepool};
    use objc2::runtime::{AnyClass, AnyObject, Bool};
    use objc2_foundation::{NSArray, NSData, NSDictionary, NSString};

    #[link(name = "Vision", kind = "framework")]
    unsafe extern "C" {}

    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CgPoint {
        x: f64,
        y: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CgSize {
        width: f64,
        height: f64,
    }
    #[repr(C)]
    #[derive(Clone, Copy)]
    struct CgRect {
        origin: CgPoint,
        size: CgSize,
    }
    // SAFETY: the same layout as CoreGraphics' CGPoint, CGSize and CGRect (f64 fields on 64-bit macOS).
    unsafe impl Encode for CgPoint {
        const ENCODING: Encoding = Encoding::Struct("CGPoint", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for CgSize {
        const ENCODING: Encoding = Encoding::Struct("CGSize", &[f64::ENCODING, f64::ENCODING]);
    }
    unsafe impl Encode for CgRect {
        const ENCODING: Encoding =
            Encoding::Struct("CGRect", &[CgPoint::ENCODING, CgSize::ENCODING]);
    }

    /// VNRequestTextRecognitionLevelAccurate.
    const ACCURATE: isize = 0;
    /// Lines Vision is less sure of than this are left out.
    const MIN_CONFIDENCE: f32 = 0.3;

    pub struct Vision;

    impl Engine for Vision {
        fn read(&self, png: &[u8]) -> Result<Vec<Line>, String> {
            let (w, h) = image::ImageReader::new(std::io::Cursor::new(png))
                .with_guessed_format()
                .map_err(|e| e.to_string())?
                .into_dimensions()
                .map_err(|e| e.to_string())?;
            // SAFETY: Vision's documented API, called with objects of the right classes on this thread only.
            autoreleasepool(|_| unsafe { recognize(png, f64::from(w), f64::from(h)) })
        }
    }

    unsafe fn recognize(png: &[u8], w: f64, h: f64) -> Result<Vec<Line>, String> {
        let (Some(handler_class), Some(request_class)) = (
            AnyClass::get(c"VNImageRequestHandler"),
            AnyClass::get(c"VNRecognizeTextRequest"),
        ) else {
            return Err("this macOS has no text reading (Vision)".into());
        };
        let data = NSData::with_bytes(png);
        let options = NSDictionary::<NSString, AnyObject>::new();
        let alloc: Allocated<AnyObject> = unsafe { msg_send![handler_class, alloc] };
        let handler: Option<Retained<AnyObject>> =
            unsafe { msg_send![alloc, initWithData: &*data, options: &*options] };
        let handler = handler.ok_or("Vision could not open the picture")?;
        let request: Retained<AnyObject> = unsafe { msg_send![request_class, new] };
        let _: () = unsafe { msg_send![&*request, setRecognitionLevel: ACCURATE] };
        let _: () = unsafe { msg_send![&*request, setUsesLanguageCorrection: Bool::YES] };
        let requests = NSArray::<AnyObject>::from_slice(&[&*request]);
        let ok: Bool = unsafe {
            msg_send![&*handler, performRequests: &*requests, error: std::ptr::null_mut::<*mut AnyObject>()]
        };
        if !ok.as_bool() {
            return Err("Vision could not read the picture".into());
        }
        let results: Option<Retained<NSArray<AnyObject>>> =
            unsafe { msg_send![&*request, results] };
        let mut out = Vec::new();
        let Some(results) = results else {
            return Ok(out);
        };
        for i in 0..results.count() {
            let obs = results.objectAtIndex(i);
            let top: Option<Retained<NSArray<AnyObject>>> =
                unsafe { msg_send![&*obs, topCandidates: 1usize] };
            let Some(top) = top.filter(|t| t.count() > 0) else {
                continue;
            };
            let best = top.objectAtIndex(0);
            let confidence: f32 = unsafe { msg_send![&*best, confidence] };
            let text: Option<Retained<NSString>> = unsafe { msg_send![&*best, string] };
            let Some(text) = text.map(|t| t.to_string()).filter(|t| !t.trim().is_empty()) else {
                continue;
            };
            if confidence < MIN_CONFIDENCE {
                continue;
            }
            // Normalized (0..1), origin at the bottom left.
            let bb: CgRect = unsafe { msg_send![&*obs, boundingBox] };
            let x0 = (bb.origin.x * w).round() as i32;
            let y0 = ((1.0 - bb.origin.y - bb.size.height) * h).round() as i32;
            let x1 = ((bb.origin.x + bb.size.width) * w).round() as i32;
            let y1 = ((1.0 - bb.origin.y) * h).round() as i32;
            out.push(Line {
                text: text.trim().to_string(),
                rect: Rect {
                    x: x0.max(0),
                    y: y0.max(0),
                    width: (x1 - x0).max(1),
                    height: (y1 - y0).max(1),
                },
            });
        }
        Ok(out)
    }
}

// ---- Windows: Windows.Media.Ocr ----

#[cfg(all(windows, feature = "desktop"))]
mod winocr {
    use super::{Engine, Line};
    use crate::screen::Rect;
    use windows::Graphics::Imaging::{BitmapDecoder, BitmapPixelFormat, SoftwareBitmap};
    use windows::Media::Ocr::OcrEngine;
    use windows::Storage::Streams::{DataWriter, InMemoryRandomAccessStream};

    pub struct WinOcr;

    impl Engine for WinOcr {
        fn read(&self, png: &[u8]) -> Result<Vec<Line>, String> {
            recognize(png).map_err(|e| format!("Windows text reading: {e}"))
        }
    }

    fn recognize(png: &[u8]) -> windows::core::Result<Vec<Line>> {
        let stream = InMemoryRandomAccessStream::new()?;
        let writer = DataWriter::CreateDataWriter(&stream.GetOutputStreamAt(0)?)?;
        writer.WriteBytes(png)?;
        writer.StoreAsync()?.join()?;
        writer.FlushAsync()?.join()?;
        stream.Seek(0)?;
        let decoder = BitmapDecoder::CreateAsync(&stream)?.join()?;
        let mut bitmap = decoder.GetSoftwareBitmapAsync()?.join()?;
        if bitmap.BitmapPixelFormat()? != BitmapPixelFormat::Bgra8 {
            bitmap = SoftwareBitmap::Convert(&bitmap, BitmapPixelFormat::Bgra8)?;
        }
        // The languages of the user's profile (an engine exists for any language pack with text reading).
        let engine = OcrEngine::TryCreateFromUserProfileLanguages()?;
        let result = engine.RecognizeAsync(&bitmap)?.join()?;
        let mut out = Vec::new();
        for line in &result.Lines()? {
            let text = line.Text()?.to_string();
            if text.trim().is_empty() {
                continue;
            }
            // A line has no box of its own: its words' boxes joined.
            let (mut x0, mut y0, mut x1, mut y1) = (f32::MAX, f32::MAX, f32::MIN, f32::MIN);
            for word in &line.Words()? {
                let r = word.BoundingRect()?;
                x0 = x0.min(r.X);
                y0 = y0.min(r.Y);
                x1 = x1.max(r.X + r.Width);
                y1 = y1.max(r.Y + r.Height);
            }
            if x1 <= x0 || y1 <= y0 {
                continue;
            }
            out.push(Line {
                text: text.trim().to_string(),
                rect: Rect {
                    x: x0.round() as i32,
                    y: y0.round() as i32,
                    width: ((x1 - x0).round() as i32).max(1),
                    height: ((y1 - y0).round() as i32).max(1),
                },
            });
        }
        Ok(out)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::screen::Window;

    struct Fake {
        lines: Vec<Line>,
        delay: Duration,
    }

    impl Engine for Fake {
        fn read(&self, _png: &[u8]) -> Result<Vec<Line>, String> {
            std::thread::sleep(self.delay);
            Ok(self.lines.clone())
        }
    }

    fn rect(x: i32, y: i32, width: i32, height: i32) -> Rect {
        Rect {
            x,
            y,
            width,
            height,
        }
    }

    fn line(text: &str, r: Rect) -> Line {
        Line {
            text: text.into(),
            rect: r,
        }
    }

    fn part(role: &str, name: &str, value: &str, r: Rect) -> Element {
        Element {
            window: 7,
            role: role.into(),
            name: name.into(),
            value: value.into(),
            state: None,
            rect: r,
            enabled: true,
            focused: false,
            password: false,
        }
    }

    /// One 2000x1000 screen pictured at half size (a 1000x500 picture), a window over all of it, and two parts.
    fn seen(png: &str) -> Seen {
        Seen {
            screens: vec![Screen {
                index: 0,
                primary: true,
                rect: rect(0, 0, 2000, 1000),
                scale: 0.5,
                png: png.into(),
            }],
            windows: vec![Window {
                id: 7,
                title: "Remote desktop".into(),
                app: "viewer".into(),
                pid: 1,
                rect: rect(0, 0, 2000, 1000),
                focused: true,
                minimized: false,
                maximized: true,
            }],
            elements: vec![
                part("button", "Sign in", "", rect(100, 100, 200, 60)),
                part("edit", "Search", "weather today", rect(600, 100, 600, 60)),
            ],
            notes: vec![],
        }
    }

    fn fake(lines: Vec<Line>, delay_ms: u64) -> Option<Arc<dyn Engine>> {
        Some(Arc::new(Fake {
            lines,
            delay: Duration::from_millis(delay_ms),
        }))
    }

    #[test]
    fn read_lines_join_the_parts_after_the_others_without_doubles() {
        let lines = vec![
            // Repeats the button (overlaps, same words in another case): left out.
            line("SIGN IN", rect(60, 55, 90, 20)),
            // Contained in the field's value and over it: left out.
            line("weather", rect(320, 55, 80, 20)),
            // Same words as the button but far from it: kept.
            line("Sign in", rect(800, 400, 60, 20)),
            // Text with no part (a canvas): kept.
            line("Total: 42 items", rect(400, 250, 150, 20)),
        ];
        let mut r = Reader::with_engine(fake(lines, 0), READ_BUDGET);
        let mut s = seen("aGVsbG8=");
        let (read, note) = r.read(&s);
        assert!(note.is_none());
        assert_eq!(read.len(), 4);
        let first = merge(&mut s, read.into_iter().map(|(_, e)| e).collect());
        assert_eq!(
            first,
            Some(2),
            "read parts come after the accessibility parts"
        );
        assert_eq!(s.elements.len(), 4);
        assert_eq!(s.elements[0].name, "Sign in");
        assert_eq!(s.elements[1].name, "Search");
        let a = &s.elements[2];
        assert_eq!((a.role.as_str(), a.name.as_str()), ("text", "Sign in"));
        // Picture box 800,400 60x20 at scale 0.5 is 1600,800 120x40 on the screen, in the window under it.
        assert_eq!(a.rect, rect(1600, 800, 120, 40));
        assert_eq!(a.window, 7);
        assert_eq!(s.elements[3].name, "Total: 42 items");
        // Nothing new read: nothing added, numbers unchanged.
        let mut again = seen("aGVsbG8=");
        assert_eq!(merge(&mut again, vec![]), None);
        assert_eq!(again.elements.len(), 2);
    }

    #[test]
    fn a_line_over_a_password_field_is_never_kept() {
        let mut s = seen("aGVsbG8=");
        s.elements[1].password = true;
        let over = part("text", "hunter2", "", rect(700, 110, 100, 30));
        assert_eq!(merge(&mut s, vec![over]), None);
    }

    #[test]
    fn no_engine_gives_the_picture_alone_and_one_note_once() {
        let mut r = Reader::with_engine(None, READ_BUDGET);
        // No picture sent (picture: none): nothing read and nothing said, not even the note.
        let (read, note) = r.read(&seen(""));
        assert!(read.is_empty() && note.is_none());
        let (read, note) = r.read(&seen("aGVsbG8="));
        assert!(read.is_empty());
        assert_eq!(note.as_deref(), Some(NO_ENGINE));
        let (read, note) = r.read(&seen("aGVsbG8="));
        assert!(read.is_empty() && note.is_none(), "said once a session");
    }

    #[test]
    fn a_slow_reader_leaves_the_look_without_text_and_one_line() {
        let mut r = Reader::with_engine(
            fake(vec![line("late", rect(0, 0, 10, 10))], 400),
            Duration::from_millis(50),
        );
        let t = Instant::now();
        let (read, note) = r.read(&seen("aGVsbG8="));
        assert!(
            t.elapsed() < Duration::from_millis(300),
            "the look does not wait for it"
        );
        assert!(read.is_empty());
        assert!(note.unwrap().contains("could not be read this time"));
    }

    #[test]
    fn a_crop_maps_its_picture_boxes_back_by_offset_and_scale() {
        // A crop of the box 500,300 400x200 pictured at 2 picture pixels per screen point (a sharp screen).
        let crop = Screen {
            index: 1,
            primary: false,
            rect: rect(500, 300, 400, 200),
            scale: 2.0,
            png: String::new(),
        };
        assert_eq!(
            to_screen(&crop, &rect(100, 40, 200, 30)),
            rect(550, 320, 100, 15)
        );
        // A screen left of the main one (negative places), pictured at a quarter.
        let left = Screen {
            index: 2,
            primary: false,
            rect: rect(-1920, 0, 1920, 1080),
            scale: 0.25,
            png: String::new(),
        };
        assert_eq!(
            to_screen(&left, &rect(10, 20, 30, 5)),
            rect(-1880, 80, 120, 20)
        );
    }

    #[test]
    fn earlier_read_parts_stay_where_nothing_changed() {
        let old = vec![
            part("text", "top", "", rect(100, 100, 50, 10)),
            part("text", "middle", "", rect(500, 500, 50, 10)),
            part("text", "other screen", "", rect(2500, 100, 50, 10)),
        ];
        let screen = rect(0, 0, 2000, 1000);
        let same: Vec<String> = carry(&old, &screen, None)
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(same, ["top", "middle"]);
        let changed = rect(400, 400, 300, 300);
        let kept: Vec<String> = carry(&old, &screen, Some(&changed))
            .into_iter()
            .map(|e| e.name)
            .collect();
        assert_eq!(kept, ["top"], "the changed box is read again");
    }

    #[test]
    fn a_look_lists_read_text_with_its_box_in_the_picture() {
        let mut s = seen("aGVsbG8=");
        let first = merge(
            &mut s,
            vec![part("text", "Total: 42 items", "", rect(800, 500, 300, 40))],
        );
        let (t, pics) = crate::screen_loop::describe_read(&s, None, first);
        assert_eq!(pics.len(), 1);
        let head = t.find("Text read from the pictures").expect("heading");
        assert!(
            t.find("1: edit \"Search\"").unwrap() < head,
            "accessibility parts first"
        );
        // Middle 950,520 and box 800,500 300x40 on the screen, at half size in the picture.
        assert!(
            t.contains("2: text \"Total: 42 items\" @ 0:475,260 box 400,250 150x20"),
            "{t}"
        );
        let (plain, _) = crate::screen_loop::describe_read(&s, None, None);
        assert!(!plain.contains("Text read from"));
    }

    #[test]
    fn tesseract_tsv_becomes_lines_with_boxes() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
1\t1\t0\t0\t0\t0\t0\t0\t900\t500\t-1\t\n\
4\t1\t1\t1\t1\t0\t20\t30\t200\t20\t-1\t\n\
5\t1\t1\t1\t1\t1\t20\t30\t60\t18\t96.1\tSave\n\
5\t1\t1\t1\t1\t2\t90\t32\t130\t18\t91.0\tchanges\n\
5\t1\t1\t1\t1\t3\t230\t30\t10\t10\t12.0\t~\n\
5\t1\t2\t1\t1\t1\t400\t300\t80\t22\t88.5\tCancel\n\
5\t1\t2\t1\t2\t1\t400\t340\t50\t20\t90\t \n";
        let lines = parse_tsv(tsv);
        assert_eq!(
            lines,
            vec![
                line("Save changes", rect(20, 30, 200, 20)),
                line("Cancel", rect(400, 300, 80, 22)),
            ]
        );
        assert!(parse_tsv("").is_empty());
        assert!(parse_tsv("garbage\nno tabs here\n").is_empty());
    }

    /// Live (macOS): reads a screenshot of this Mac with Vision and prints what it read and how long it took.
    /// `cargo test --lib screen_ocr::tests::live_vision -- --ignored --nocapture`
    #[cfg(all(target_os = "macos", feature = "desktop"))]
    #[test]
    #[ignore]
    fn live_vision() {
        let path = std::env::var("OCR_PNG").unwrap_or_else(|_| "/tmp/jagnar-ocr-live.png".into());
        if !std::path::Path::new(&path).exists() {
            let ok = std::process::Command::new("/usr/sbin/screencapture")
                .args(["-x", "-t", "png", &path])
                .status()
                .is_ok_and(|s| s.success());
            assert!(ok, "screencapture failed");
        }
        let png = std::fs::read(&path).unwrap();
        let engine = system_engine().expect("Vision on a Mac");
        let t = Instant::now();
        let lines = engine.read(&png).expect("read");
        let took = t.elapsed();
        for l in &lines {
            println!(
                "{:?} @ {},{} {}x{}",
                l.text, l.rect.x, l.rect.y, l.rect.width, l.rect.height
            );
        }
        println!("{} lines in {:?}", lines.len(), took);
        assert!(!lines.is_empty());
    }
}
