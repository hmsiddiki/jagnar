//! PLAN-SEARCH 1: Jagnar's own web search, with no key and nothing to install. Several free sources are asked at the
//! same time (DuckDuckGo's plain page, Wikipedia, Google News, Mwmbl), each with a short limit; what they found is
//! merged, one line per page, the pages several sources name first. A source that refuses, or whose page changed, is
//! skipped and left alone for a while: a source that says no is never worked around.

use crate::voice_search::Hit;
use serde_json::Value;
use std::collections::HashMap;
use std::sync::{Mutex, mpsc};
use std::time::{Duration, Instant};

/// How long one source may take, and how long a search waits for the slowest.
const SOURCE_LIMIT: Duration = Duration::from_secs(5);
const SEARCH_LIMIT: Duration = Duration::from_secs(6);
/// How long a source that refused (or changed its page) is left alone.
const REST: Duration = Duration::from_secs(15 * 60);
/// How many results a search gives.
const MOST: usize = 8;

/// Why a source gave nothing.
#[derive(Debug, Clone, PartialEq)]
pub enum Fail {
    /// It said no (403, 429, a check for people), or its page is not the one we know: rested for a while.
    Refused(String),
    /// Out of reach or too slow this time: asked again next time.
    Down(String),
}

/// One place a search asks.
#[derive(Clone, Copy)]
pub struct Source {
    pub name: &'static str,
    /// How much its order counts in the merged list.
    weight: f64,
    news: bool,
    ask: fn(&str) -> Result<Vec<Hit>, Fail>,
}

const SOURCES: [Source; 4] = [
    Source {
        name: "DuckDuckGo",
        weight: 1.0,
        news: false,
        ask: duckduckgo,
    },
    Source {
        name: "Wikipedia",
        weight: 0.8,
        news: false,
        ask: wikipedia,
    },
    Source {
        name: "Google News",
        weight: 0.5,
        news: true,
        ask: google_news,
    },
    Source {
        name: "Mwmbl",
        weight: 0.4,
        news: false,
        ask: mwmbl,
    },
];

/// The sources left alone for now, and until when.
#[derive(Default)]
pub struct Resting(Mutex<HashMap<&'static str, Instant>>);

impl Resting {
    fn rests(&self, name: &str) -> bool {
        let m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        m.get(name).is_some_and(|until| Instant::now() < *until)
    }

    fn rest(&self, name: &'static str, how_long: Duration) {
        let mut m = self.0.lock().unwrap_or_else(|e| e.into_inner());
        m.insert(name, Instant::now() + how_long);
    }
}

/// Searches every source at once; `news` puts the news reports first.
pub fn search(query: &str, news: bool) -> Result<Vec<Hit>, String> {
    static RESTING: std::sync::LazyLock<Resting> = std::sync::LazyLock::new(Resting::default);
    search_with(&SOURCES, &RESTING, query, news, SEARCH_LIMIT)
}

fn search_with(
    sources: &[Source],
    resting: &Resting,
    query: &str,
    news: bool,
    limit: Duration,
) -> Result<Vec<Hit>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("Nothing to search for.".into());
    }
    let (tx, rx) = mpsc::channel();
    let mut why: Vec<String> = Vec::new();
    let mut waiting = 0;
    for (i, s) in sources.iter().enumerate() {
        if resting.rests(s.name) {
            why.push(format!("{} refused a short while ago", s.name));
            continue;
        }
        waiting += 1;
        let (tx, q, ask) = (tx.clone(), query.to_string(), s.ask);
        std::thread::spawn(move || {
            let _ = tx.send((i, ask(&q)));
        });
    }
    drop(tx);
    let deadline = Instant::now() + limit;
    let mut found: Vec<(usize, Vec<Hit>)> = Vec::new();
    let mut answered = vec![false; sources.len()];
    while waiting > 0 {
        let left = deadline.saturating_duration_since(Instant::now());
        let Ok((i, r)) = rx.recv_timeout(left) else {
            break;
        };
        waiting -= 1;
        answered[i] = true;
        let name = sources[i].name;
        match r {
            Ok(hits) => found.push((i, hits)),
            Err(Fail::Refused(e)) => {
                resting.rest(name, REST);
                why.push(format!("{name}: {e}"));
            }
            Err(Fail::Down(e)) => why.push(format!("{name}: {e}")),
        }
    }
    if found.is_empty() {
        for (i, s) in sources.iter().enumerate() {
            if !answered[i] && !resting.rests(s.name) {
                why.push(format!("{} was too slow", s.name));
            }
        }
        return Err(format!("The search did not work: {}.", why.join("; ")));
    }
    // The same order whichever source answered first.
    found.sort_by_key(|(i, _)| *i);
    let lists: Vec<(f64, Vec<Hit>)> = found
        .into_iter()
        .map(|(i, hits)| {
            let s = &sources[i];
            // Asked for news, the news source leads; else its reports only join in.
            (if news && s.news { 2.0 } else { s.weight }, hits)
        })
        .collect();
    Ok(merge(lists, MOST))
}

/// One list from several: a page's score is the sum of its places in the lists (a higher place and a heavier source
/// count more), so a page several sources name comes first. Its longest text is kept.
fn merge(lists: Vec<(f64, Vec<Hit>)>, most: usize) -> Vec<Hit> {
    let mut all: Vec<(f64, Hit)> = Vec::new();
    let mut at: HashMap<String, usize> = HashMap::new();
    for (weight, hits) in lists {
        for (place, h) in hits.into_iter().enumerate() {
            let score = weight / (place as f64 + 5.0);
            match at.get(&page_key(&h.url)) {
                Some(&i) => {
                    all[i].0 += score;
                    if h.text.chars().count() > all[i].1.text.chars().count() {
                        all[i].1.text = h.text;
                    }
                }
                None => {
                    at.insert(page_key(&h.url), all.len());
                    all.push((score, h));
                }
            }
        }
    }
    all.sort_by(|a, b| b.0.total_cmp(&a.0));
    all.into_iter().take(most).map(|(_, h)| h).collect()
}

/// The same page under its small differences: http or https, "www.", a slash at the end, a place in the page.
fn page_key(url: &str) -> String {
    let u = url.split('#').next().unwrap_or(url);
    let u = u.split_once("://").map_or(u, |(_, rest)| rest);
    let (host, path) = u.split_once('/').unwrap_or((u, ""));
    let host = host.to_ascii_lowercase();
    format!(
        "{}/{}",
        host.strip_prefix("www.").unwrap_or(&host),
        path.trim_end_matches('/')
    )
}

// ---- the sources ----

fn get(url: &str, query: &[(&str, &str)]) -> Result<String, Fail> {
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(SOURCE_LIMIT))
        .http_status_as_error(false)
        .user_agent("Mozilla/5.0 (compatible; Jagnar)")
        .build()
        .into();
    let mut r = agent
        .get(url)
        .query_pairs(query.iter().copied())
        .call()
        .map_err(|e| Fail::Down(format!("could not be reached ({e})")))?;
    let status = r.status().as_u16();
    // DuckDuckGo answers 202 with a check for people.
    if matches!(status, 202 | 401 | 403 | 418 | 429) {
        return Err(Fail::Refused(format!("it refused ({status})")));
    }
    if !(200..300).contains(&status) {
        return Err(Fail::Down(format!("it answered {status}")));
    }
    r.body_mut()
        .with_config()
        .limit(3 * 1024 * 1024)
        .read_to_string()
        .map_err(|e| Fail::Down(format!("its answer broke off ({e})")))
}

fn changed() -> Fail {
    Fail::Refused("its answer has another form now".into())
}

fn duckduckgo(query: &str) -> Result<Vec<Hit>, Fail> {
    duckduckgo_hits(&get("https://html.duckduckgo.com/html/", &[("q", query)])?)
}

fn wikipedia(query: &str) -> Result<Vec<Hit>, Fail> {
    let (lang, _) = language(query);
    let text = get(
        &format!("https://{lang}.wikipedia.org/w/api.php"),
        &[
            ("action", "query"),
            ("format", "json"),
            ("formatversion", "2"),
            ("generator", "search"),
            ("gsrsearch", query),
            ("gsrlimit", "4"),
            ("prop", "extracts|info"),
            ("inprop", "url"),
            ("exintro", "1"),
            ("explaintext", "1"),
            ("exsentences", "3"),
            ("exlimit", "max"),
        ],
    )?;
    wikipedia_hits(&text)
}

fn google_news(query: &str) -> Result<Vec<Hit>, Fail> {
    let (lang, country) = language(query);
    let hl = if lang == "en" { "en-US" } else { lang };
    let text = get(
        "https://news.google.com/rss/search",
        &[
            ("q", query),
            ("hl", hl),
            ("gl", country),
            ("ceid", &format!("{country}:{lang}")),
        ],
    )?;
    google_news_hits(&text)
}

fn mwmbl(query: &str) -> Result<Vec<Hit>, Fail> {
    mwmbl_hits(&get(
        "https://api.mwmbl.org/api/v1/search/",
        &[("s", query)],
    )?)
}

/// The language (and a country for the news) whose script the question is written in; Latin letters read as English.
fn language(query: &str) -> (&'static str, &'static str) {
    let has = |from: char, to: char| query.chars().any(|c| (from..=to).contains(&c));
    if has('\u{0980}', '\u{09FF}') {
        ("bn", "BD")
    } else if has('\u{0900}', '\u{097F}') {
        ("hi", "IN")
    } else if has('\u{0600}', '\u{06FF}') {
        ("ar", "EG")
    } else if has('\u{0400}', '\u{04FF}') {
        ("ru", "RU")
    } else if has('\u{3040}', '\u{30FF}') {
        ("ja", "JP")
    } else if has('\u{AC00}', '\u{D7AF}') {
        ("ko", "KR")
    } else if has('\u{4E00}', '\u{9FFF}') {
        ("zh", "CN")
    } else {
        ("en", "US")
    }
}

/// DuckDuckGo's plain page: each result's link (`result__a`) and its snippet (`result__snippet`). Advertisements
/// (`result--ad`) are left out.
fn duckduckgo_hits(page: &str) -> Result<Vec<Hit>, Fail> {
    let blocks: Vec<&str> = page.split("class=\"result results_links").skip(1).collect();
    if blocks.is_empty() {
        return if page.contains("no-results") {
            Ok(Vec::new())
        } else {
            Err(changed())
        };
    }
    let mut out = Vec::new();
    for b in blocks {
        let classes = b.split('"').next().unwrap_or("");
        if classes.contains("result--ad") {
            continue;
        }
        let Some((tag, title)) = element(b, "result__a") else {
            continue;
        };
        let Some(url) = attribute(tag, "href").and_then(|h| real_address(&unescape(h))) else {
            continue;
        };
        let text = element(b, "result__snippet").map_or("", |(_, t)| t);
        out.push(hit(title, &url, text));
    }
    if out.is_empty() {
        return Err(changed());
    }
    Ok(out)
}

/// The first `<a …class="name"…>…</a>` in a piece of a page: its opening tag and what it holds.
fn element<'a>(html: &'a str, class: &str) -> Option<(&'a str, &'a str)> {
    let at = html.find(&format!("class=\"{class}\""))?;
    let open = html[..at].rfind('<')?;
    let close = at + html[at..].find('>')?;
    let end = close + html[close..].find("</a>")?;
    Some((&html[open..close], &html[close + 1..end]))
}

fn attribute<'a>(tag: &'a str, name: &str) -> Option<&'a str> {
    let from = tag.find(&format!("{name}=\""))? + name.len() + 2;
    tag[from..].split('"').next()
}

/// DuckDuckGo's links go through its own address, with the page's in `uddg`.
fn real_address(href: &str) -> Option<String> {
    let url = match href.split_once("uddg=") {
        Some((_, rest)) => percent_decode(rest.split('&').next().unwrap_or("")),
        None => href.to_string(),
    };
    (url.starts_with("https://") || url.starts_with("http://")).then_some(url)
}

/// Wikipedia's search with the start of each page (`query.pages`, in the order of `index`).
fn wikipedia_hits(text: &str) -> Result<Vec<Hit>, Fail> {
    let v: Value = serde_json::from_str(text).map_err(|_| changed())?;
    // Nothing found: an answer without "query".
    let mut pages: Vec<&Value> = v["query"]["pages"]
        .as_array()
        .map(|l| l.iter().collect())
        .unwrap_or_default();
    pages.sort_by_key(|p| p["index"].as_i64().unwrap_or(i64::MAX));
    Ok(pages
        .into_iter()
        .filter_map(|p| {
            Some(plain_hit(
                p["title"].as_str()?,
                p["fullurl"].as_str()?,
                p["extract"].as_str().unwrap_or(""),
            ))
        })
        .collect())
}

/// Google News' feed: the report, who wrote it and when.
fn google_news_hits(feed: &str) -> Result<Vec<Hit>, Fail> {
    if !feed.contains("<rss") {
        return Err(changed());
    }
    Ok(feed
        .split("<item>")
        .skip(1)
        .filter_map(|i| {
            let part = |name: &str| {
                let from = i.find(&format!("<{name}"))?;
                let from = from + i[from..].find('>')? + 1;
                let to = from + i[from..].find(&format!("</{name}>"))?;
                Some(unescape(&i[from..to]))
            };
            let url = part("link")?;
            let when = part("pubDate").unwrap_or_default();
            let who = part("source").unwrap_or_default();
            Some(plain_hit(
                &part("title")?,
                &url,
                format!("News, {}. {who}", when.trim_end_matches(" GMT")).trim_end(),
            ))
        })
        .take(6)
        .collect())
}

/// Mwmbl's own index: titles and texts come in pieces (`value`), the matched words bold.
fn mwmbl_hits(text: &str) -> Result<Vec<Hit>, Fail> {
    let v: Value = serde_json::from_str(text).map_err(|_| changed())?;
    let list = v.as_array().ok_or_else(changed)?;
    let join = |v: &Value| -> String {
        v.as_array()
            .map(|l| l.iter().filter_map(|p| p["value"].as_str()).collect())
            .unwrap_or_default()
    };
    Ok(list
        .iter()
        .filter_map(|r| {
            Some(plain_hit(
                &join(&r["title"]),
                r["url"].as_str()?,
                &join(&r["extract"]),
            ))
        })
        .take(6)
        .collect())
}

// ---- text ----

/// A result from pieces of a page (tags and entities in them).
fn hit(title: &str, url: &str, text: &str) -> Hit {
    let plain = |s: &str| unescape(&crate::voice_search::strip_tags(s));
    plain_hit(&plain(title), url, &plain(text))
}

fn plain_hit(title: &str, url: &str, text: &str) -> Hit {
    Hit {
        title: crate::voice_search::cut(title, 120),
        url: url.to_string(),
        text: crate::voice_search::cut(text, 400),
    }
}

/// HTML's and XML's entities as the characters they stand for.
pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut rest = s;
    while let Some(at) = rest.find('&') {
        out.push_str(&rest[..at]);
        rest = &rest[at..];
        let end = rest
            .char_indices()
            .take(12)
            .find(|(_, c)| *c == ';')
            .map(|(i, _)| i);
        let c = end.and_then(|end| match &rest[1..end] {
            "amp" => Some('&'),
            "lt" => Some('<'),
            "gt" => Some('>'),
            "quot" => Some('"'),
            "apos" => Some('\''),
            "nbsp" => Some(' '),
            "hellip" => Some('…'),
            "ndash" => Some('–'),
            "mdash" => Some('—'),
            "bull" => Some('•'),
            "middot" => Some('·'),
            "lsquo" => Some('‘'),
            "rsquo" => Some('’'),
            "ldquo" => Some('“'),
            "rdquo" => Some('”'),
            "laquo" => Some('«'),
            "raquo" => Some('»'),
            "copy" => Some('©'),
            "reg" => Some('®'),
            "trade" => Some('™'),
            "deg" => Some('°'),
            "times" => Some('×'),
            "euro" => Some('€'),
            "pound" => Some('£'),
            "eacute" => Some('é'),
            "egrave" => Some('è'),
            "agrave" => Some('à'),
            "ccedil" => Some('ç'),
            "auml" => Some('ä'),
            "ouml" => Some('ö'),
            "uuml" => Some('ü'),
            "ntilde" => Some('ñ'),
            "szlig" => Some('ß'),
            n => n.strip_prefix('#').and_then(|n| {
                let code = match n.strip_prefix(['x', 'X']) {
                    Some(hex) => u32::from_str_radix(hex, 16).ok()?,
                    None => n.parse().ok()?,
                };
                char::from_u32(code)
            }),
        });
        match (c, end) {
            (Some(c), Some(end)) => {
                out.push(c);
                rest = &rest[end + 1..];
            }
            _ => {
                out.push('&');
                rest = &rest[1..];
            }
        }
    }
    out.push_str(rest);
    out
}

fn percent_decode(s: &str) -> String {
    let b = s.as_bytes();
    let mut out = Vec::with_capacity(b.len());
    let mut i = 0;
    while i < b.len() {
        let hex = (b[i] == b'%')
            .then(|| b.get(i + 1..i + 3))
            .flatten()
            .and_then(|h| std::str::from_utf8(h).ok())
            .and_then(|h| u8::from_str_radix(h, 16).ok());
        match hex {
            Some(v) => {
                out.push(v);
                i += 3;
            }
            None => {
                out.push(b[i]);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

#[cfg(test)]
#[path = "web_find_tests.rs"]
mod tests;
