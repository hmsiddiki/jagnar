//! PLAN-SEARCH 3: reads a page of the public web for an agent or the voice: its title and its real text, without
//! menus, scripts and advertisements. Limits on time and size; never this computer or its network (`web_outside`,
//! also after a redirect). A page that is empty until its scripts ran is read through Jagnar's headless browser,
//! when one is there. A site that refuses is not worked around.

use crate::web_find::unescape;
use crate::web_outside::{Allow, Door, Inside, Outside, outside};
use serde_json::{Value, json};
use std::io::Read;
use std::sync::Mutex;
use std::time::{Duration, Instant};
use ureq::ResponseExt;
use ureq::unversioned::transport::DefaultConnector;

const LIMIT: Duration = Duration::from_secs(20);
const MOST_BYTES: u64 = 5 * 1024 * 1024;
/// The most text kept of one page, and how much of it one answer gives (characters).
const MOST_TEXT: usize = 300_000;
const PORTION: usize = 20_000;
/// A page with less text than this and with scripts is tried in the browser.
pub const THIN: usize = 250;
/// How many found pages a search may read, how much of each it gives, and how long it waits for them.
const MOST_PAGES: usize = 3;
const PAGE_START: usize = 4_000;
pub const PAGES_LIMIT: Duration = Duration::from_secs(12);

#[derive(Debug, Clone, PartialEq)]
pub struct Page {
    /// Where it really was, after redirects.
    pub url: String,
    pub title: String,
    pub text: String,
}

/// Reads a page, in the browser when it needs its scripts.
pub fn read(url: &str) -> Result<Page, String> {
    read_with(url, &outside(), LIMIT, true)
}

/// A page for the master's `web_read`: a portion of its text from `from` on, and where the next one starts.
pub fn portion(page: &Page, from: usize) -> Value {
    let all = page.text.chars().count();
    let text: String = page.text.chars().skip(from).take(PORTION).collect();
    let next = from.saturating_add(PORTION);
    json!({
        "url": page.url,
        "title": page.title,
        "text": text,
        "length": all,
        "next": (next < all).then_some(next),
    })
}

/// A page read for a search: the address the search gave, and the page.
#[derive(Debug, Clone)]
pub struct Found {
    pub asked: String,
    pub page: Page,
}

/// The first pages a search found, read at the same time (from the store when they were read a short while ago);
/// those that fail or are slower than `limit` are left out.
pub fn read_found(
    db: &crate::store::Db,
    hits: &[crate::voice_search::Hit],
    pages: usize,
    limit: Duration,
) -> Vec<Found> {
    let urls: Vec<String> = hits
        .iter()
        .map(|h| h.url.clone())
        // Google News' links lead to the report only through a script.
        .filter(|u| u.starts_with("http") && !u.starts_with("https://news.google.com/"))
        .take(pages.min(MOST_PAGES))
        .collect();
    let (tx, rx) = std::sync::mpsc::channel();
    for (i, asked) in urls.into_iter().enumerate() {
        let (tx, db) = (tx.clone(), db.clone());
        std::thread::spawn(move || {
            let Ok(url) = address(&asked) else { return };
            let read = || read_with(&url, &outside(), limit, false);
            if let Ok(page) = crate::web_store::page(&db, &url, false, read) {
                let _ = tx.send((i, Found { asked, page }));
            }
        });
    }
    drop(tx);
    let deadline = Instant::now() + limit;
    let mut got: Vec<(usize, Found)> = Vec::new();
    while let Ok(p) = rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
        got.push(p);
    }
    got.sort_by_key(|(i, _)| *i);
    got.into_iter().map(|(_, f)| f).collect()
}

/// The start of a page's text, for the results of a search.
pub fn start(text: &str) -> String {
    match text.char_indices().nth(PAGE_START) {
        Some((at, _)) => format!("{}…", &text[..at]),
        None => text.to_string(),
    }
}

fn read_with(url: &str, allow: &Allow, limit: Duration, browser: bool) -> Result<Page, String> {
    let url = address(url)?;
    let agent = ureq::Agent::with_parts(
        ureq::Agent::config_builder()
            .timeout_global(Some(limit))
            .http_status_as_error(false)
            .max_redirects(8)
            // A proxy would do the lookup itself, past the check of the address.
            .proxy(None)
            .user_agent("Mozilla/5.0 (compatible; Jagnar)")
            .build(),
        DefaultConnector::default(),
        Outside(allow.clone()),
    );
    let mut res = agent.get(&url).call().map_err(|e| match &e {
        ureq::Error::Other(o) if o.is::<Inside>() => format!("{url} is not opened: {Inside}."),
        _ => format!("{url} could not be reached: {e}"),
    })?;
    let status = res.status().as_u16();
    if !(200..300).contains(&status) {
        return Err(format!("{url} answered {status}."));
    }
    let at = res.get_uri().to_string();
    let kind = res
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_ascii_lowercase();
    let mut bytes = Vec::new();
    let read = res
        .body_mut()
        .as_reader()
        .take(MOST_BYTES)
        .read_to_end(&mut bytes);
    // What came before a page broke off is still worth reading.
    if let Err(e) = read
        && bytes.is_empty()
    {
        return Err(format!("{url} could not be read: {e}"));
    }
    let media = kind.split(';').next().unwrap_or("").trim();
    let html = match media {
        "text/html" | "application/xhtml+xml" => true,
        "" => bytes.trim_ascii_start().starts_with(b"<"),
        m if m.starts_with("text/")
            || ["json", "xml", "javascript", "yaml"]
                .iter()
                .any(|k| m.ends_with(k)) =>
        {
            false
        }
        m => return Err(format!("{url} is a file ({m}), not a page with text.")),
    };
    let body = decode(&bytes, &kind);
    if !html {
        return finish(at, String::new(), body.trim().to_string());
    }
    let (mut title, mut text) = article(&body);
    if browser
        && text.chars().count() < THIN
        && body.to_ascii_lowercase().contains("<script")
        && crate::browser::find_browser().is_some()
        && let Ok((t, more)) = in_browser(&at, allow)
        && more.chars().count() > text.chars().count()
    {
        (title, text) = (t, more);
    }
    finish(at, title, text)
}

fn finish(url: String, title: String, mut text: String) -> Result<Page, String> {
    if text.is_empty() {
        return Err(format!("{url} has no text to read."));
    }
    if let Some((at, _)) = text.char_indices().nth(MOST_TEXT) {
        text.truncate(at);
    }
    Ok(Page { url, title, text })
}

/// A web address as it is sent: http or https, with letters outside ASCII and spaces in its path escaped.
pub fn address(url: &str) -> Result<String, String> {
    let url = url.trim();
    let web = ["https://", "http://"].iter().any(|s| {
        url.get(..s.len())
            .is_some_and(|start| start.eq_ignore_ascii_case(s))
    });
    if !web {
        return Err("Give a web address starting with https:// or http://.".into());
    }
    let url = url.split('#').next().unwrap_or(url);
    let mut out = String::with_capacity(url.len());
    for b in url.bytes() {
        if b.is_ascii_graphic() {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    Ok(out)
}

/// The page as text, in the letters it says it is written in (its header, else the page's own start).
fn decode(bytes: &[u8], content_type: &str) -> String {
    let named = |s: &str| {
        let from = s.find("charset=")? + 8;
        let name: String = s[from..]
            .trim_start_matches(['"', '\''])
            .chars()
            .take_while(|c| c.is_ascii_alphanumeric() || "-_:".contains(*c))
            .collect();
        encoding_rs::Encoding::for_label(name.as_bytes())
    };
    let start = String::from_utf8_lossy(&bytes[..bytes.len().min(2048)]).to_ascii_lowercase();
    let enc = named(content_type)
        .or_else(|| named(&start))
        .unwrap_or(encoding_rs::UTF_8);
    enc.decode(bytes).0.into_owned()
}

/// The page after its scripts ran. One at a time; everything it loads goes through the door.
fn in_browser(url: &str, allow: &Allow) -> Result<(String, String), String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    let door = Door::open(allow.clone())?;
    let mut b = crate::browser::Browser::launch_with(None, &door.browser_args())?;
    let _ = b.call("Page.setDownloadBehavior", json!({"behavior": "deny"}));
    b.open(url)?;
    let v = b.eval(&format!(
        "[location.protocol, document.documentElement.outerHTML.slice(0, {MOST_BYTES})]"
    ))?;
    if !matches!(v[0].as_str(), Some("http:" | "https:")) || b.status.is_some_and(|s| s >= 400) {
        return Err("The page did not open in the browser.".into());
    }
    Ok(article(v[1].as_str().unwrap_or("")))
}

// ---- the text of a page ----

/// Elements whose content is never text to read.
const NEVER: [&str; 13] = [
    "script", "style", "noscript", "svg", "template", "iframe", "select", "button", "textarea",
    "object", "canvas", "head", "math",
];
/// Elements that can be a menu, a banner or an advertisement as a whole.
const BOXES: [&str; 14] = [
    "nav", "aside", "footer", "header", "form", "div", "section", "ul", "ol", "table", "dialog",
    "menu", "span", "figure",
];
/// Class names and ids sites give to what is not the page's own text.
const CLUTTER: [&str; 44] = [
    "ad",
    "ads",
    "advert",
    "advertisement",
    "adsbygoogle",
    "sponsored",
    "sidebar",
    "breadcrumb",
    "breadcrumbs",
    "cookie",
    "cookies",
    "cookie-banner",
    "cookie-consent",
    "newsletter",
    "share",
    "sharing",
    "share-buttons",
    "social",
    "social-share",
    "related",
    "related-posts",
    "promo",
    "popup",
    "modal",
    "navbar",
    "navigation",
    "nav",
    "menu",
    "toc",
    "footer",
    "site-footer",
    "site-header",
    "comments",
    "navbox",
    "mw-editsection",
    "skip-link",
    "pagination",
    "noprint",
    "sr-only",
    "visually-hidden",
    "subscribe",
    "paywall",
    "banner",
    "infobox-nav",
];

/// The title and the real text of an HTML page.
pub fn article(html: &str) -> (String, String) {
    let lower = html.to_ascii_lowercase();
    let title = inside(&lower, "title")
        .map(|(a, b)| unescape(&html[a..b]))
        .map(|t| t.split_whitespace().collect::<Vec<_>>().join(" "))
        .unwrap_or_default();
    // The part the page itself marks as its content, when it marks one and it holds something.
    let part = inside(&lower, "main").or_else(|| {
        (lower.matches("<article").count() == 1)
            .then(|| inside(&lower, "article"))
            .flatten()
    });
    if let Some((a, b)) = part {
        let text = render(&html[a..b], &lower[a..b]);
        if text.chars().count() >= THIN {
            return (title, text);
        }
    }
    (title, render(html, &lower))
}

/// Where the first element of a name starts and ends (its content).
fn inside(lower: &str, name: &str) -> Option<(usize, usize)> {
    let mut from = 0;
    loop {
        let at = from + lower[from..].find(&format!("<{name}"))?;
        if tag_name(&lower[at + 1..]) == name {
            let open = tag_end(lower, at)?;
            let (close, _) = end_of(lower, open, name)?;
            return Some((open, close));
        }
        from = at + 1;
    }
}

fn tag_name(s: &str) -> &str {
    let n = s
        .find(|c: char| !(c.is_ascii_alphanumeric() || c == '-'))
        .unwrap_or(s.len());
    &s[..n]
}

/// Just past a tag's ">", which may also stand inside its quoted values.
fn tag_end(s: &str, at: usize) -> Option<usize> {
    let mut quote = None;
    for (i, c) in s.as_bytes()[at..].iter().enumerate() {
        match (quote, c) {
            (Some(q), c) if q == *c => quote = None,
            (Some(_), _) => {}
            // A quote opens a value only after "="; a stray one in a broken tag does not swallow the page.
            (None, b'"' | b'\'') if s.as_bytes()[at + i - 1] == b'=' => quote = Some(*c),
            (None, b'>') => return Some(at + i + 1),
            _ => {}
        }
    }
    None
}

/// Where an element's closing tag starts and ends, counting elements of the same name inside it.
fn end_of(lower: &str, from: usize, name: &str) -> Option<(usize, usize)> {
    let mut depth = 1;
    let mut at = from;
    while let Some(i) = lower[at..].find('<') {
        let t = at + i;
        at = t + 1;
        let (closing, rest) = match lower[at..].strip_prefix('/') {
            Some(r) => (true, r),
            None => (false, &lower[at..]),
        };
        if tag_name(rest) != name {
            continue;
        }
        if !closing {
            depth += 1;
            continue;
        }
        depth -= 1;
        if depth == 0 {
            let end = lower[t..].find('>').map_or(lower.len(), |e| t + e + 1);
            return Some((t, end));
        }
    }
    None
}

fn value<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let at = tag.find(&format!(" {name}="))? + name.len() + 2;
    let v = &tag[at..];
    match v.chars().next()? {
        q @ ('"' | '\'') => v[1..].split(q).next(),
        _ => v.split([' ', '>']).next(),
    }
}

/// Whether an element is not the page's own text: by its name, its role, or what the site calls it.
fn clutter(name: &str, tag: &str, content: &str) -> bool {
    if matches!(
        name,
        "nav" | "aside" | "footer" | "form" | "dialog" | "menu"
    ) {
        return true;
    }
    // A header may hold the page's heading; without one it is the site's banner.
    if name == "header" && !content.contains("<h1") {
        return true;
    }
    if matches!(
        value(tag, "role"),
        Some(
            "navigation"
                | "banner"
                | "contentinfo"
                | "complementary"
                | "search"
                | "dialog"
                | "alertdialog"
        )
    ) || value(tag, "aria-hidden") == Some("true")
        || value(tag, "style").is_some_and(|s| s.replace(' ', "").contains("display:none"))
    {
        return true;
    }
    ["class", "id"]
        .iter()
        .any(|a| value(tag, a).is_some_and(|v| v.split_whitespace().any(|w| CLUTTER.contains(&w))))
}

struct Line {
    text: String,
    /// How many of its characters stand in links.
    linked: usize,
}

fn render(html: &str, lower: &str) -> String {
    let mut lines: Vec<Line> = Vec::new();
    let mut now = Line {
        text: String::new(),
        linked: 0,
    };
    let (mut link, mut pre) = (false, false);
    // How often an element's end may still be looked for in vain: a broken (or hostile) page stays quick to read.
    let mut tries = 60;
    let mut i = 0;
    while i < html.len() {
        let Some(open) = html[i..].find('<').map(|n| i + n) else {
            add(&mut lines, &mut now, &html[i..], link, pre);
            break;
        };
        add(&mut lines, &mut now, &html[i..open], link, pre);
        if lower[open..].starts_with("<!--") {
            i = lower[open + 4..]
                .find("-->")
                .map_or(html.len(), |n| open + 4 + n + 3);
            continue;
        }
        let closing = lower[open + 1..].starts_with('/');
        let name = tag_name(&lower[open + 1 + closing as usize..]);
        if name.is_empty() && !lower[open + 1..].starts_with(['!', '?', '/']) {
            add(&mut lines, &mut now, "<", link, pre);
            i = open + 1;
            continue;
        }
        let Some(end) = tag_end(lower, open) else {
            break;
        };
        i = end;
        if !closing && NEVER.contains(&name) && !lower[open..end].ends_with("/>") {
            if tries == 0 {
                continue;
            }
            match end_of(lower, end, name) {
                Some((_, after)) => i = after,
                None => tries -= 1,
            }
            continue;
        }
        if !closing && tries > 0 && BOXES.contains(&name) {
            let tag = &lower[open..end];
            // Only the header needs its content looked at.
            let whole =
                (name == "header" || clutter(name, tag, "<h1")).then(|| end_of(lower, end, name));
            match whole {
                Some(Some((close, after))) if clutter(name, tag, &lower[end..close]) => {
                    // A box around most of the page is the page (a form around everything, "with-sidebar").
                    if (after - open) * 2 < html.len() {
                        i = after;
                        flush(&mut lines, &mut now);
                        continue;
                    }
                    tries -= 1;
                }
                Some(_) => tries -= 1,
                None => {}
            }
        }
        match name {
            "a" => link = !closing,
            "pre" => {
                flush(&mut lines, &mut now);
                pre = !closing;
            }
            "td" | "th" if closing => now.text.push_str(" | "),
            "li" if !closing => {
                flush(&mut lines, &mut now);
                now.text.push_str("- ");
            }
            "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
                flush(&mut lines, &mut now);
                if !closing {
                    let deep = (name.as_bytes()[1] - b'0') as usize;
                    now.text.push_str(&"#".repeat(deep));
                    now.text.push(' ');
                }
            }
            "p" | "br" | "div" | "tr" | "li" | "ul" | "ol" | "dl" | "dt" | "dd" | "table"
            | "section" | "article" | "main" | "blockquote" | "hr" | "figure" | "figcaption"
            | "details" | "summary" | "header" | "address" => flush(&mut lines, &mut now),
            _ => {}
        }
    }
    flush(&mut lines, &mut now);
    without_link_lists(&lines)
}

/// Text of the page joins the line being made: its white space as one space, but as written in a code block.
fn add(lines: &mut Vec<Line>, now: &mut Line, raw: &str, link: bool, pre: bool) {
    if raw.is_empty() {
        return;
    }
    let text = unescape(raw);
    if pre {
        for (n, l) in text.split('\n').enumerate() {
            if n > 0 {
                lines.push(std::mem::replace(
                    now,
                    Line {
                        text: String::new(),
                        linked: 0,
                    },
                ));
            }
            now.text.push_str(l.trim_end_matches('\r'));
        }
        return;
    }
    for c in text.chars() {
        if c.is_whitespace() {
            if !now.text.is_empty() && !now.text.ends_with(' ') {
                now.text.push(' ');
            }
        } else {
            now.text.push(c);
            now.linked += link as usize;
        }
    }
}

fn flush(lines: &mut Vec<Line>, now: &mut Line) {
    let l = std::mem::replace(
        now,
        Line {
            text: String::new(),
            linked: 0,
        },
    );
    let t = l.text.trim_end_matches([' ', '|']);
    // Only a mark with nothing behind it: an empty item, heading or row.
    if t.chars().any(|c| !matches!(c, '-' | '#' | '|' | ' ')) {
        lines.push(Line {
            text: t.to_string(),
            linked: l.linked,
        });
    }
}

/// Leaves out runs of short lines that are only links (menus no name gives away), unless they are the page.
fn without_link_lists(lines: &[Line]) -> String {
    let only_link = |l: &Line| {
        let marks = l.text.trim_start_matches(['-', '#', ' ']);
        let n = marks.chars().filter(|c| !c.is_whitespace()).count();
        n < 60 && l.linked > 0 && l.linked * 10 >= n * 8
    };
    let mut kept: Vec<&str> = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        let run = lines[i..].iter().take_while(|l| only_link(l)).count();
        if run < 4 {
            kept.extend(lines[i..i + run.max(1)].iter().map(|l| l.text.as_str()));
        }
        i += run.max(1);
    }
    let all: Vec<&str> = lines.iter().map(|l| l.text.as_str()).collect();
    let (kept, all) = (kept.join("\n"), all.join("\n"));
    let text = if kept.len() * 3 >= all.len() {
        kept
    } else {
        all
    };
    text.trim_matches('\n').to_string()
}

#[cfg(test)]
#[path = "web_read_tests.rs"]
mod tests;
