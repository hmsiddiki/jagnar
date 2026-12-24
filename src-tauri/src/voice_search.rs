//! S6: fresh facts for the voice and the agents. With the user's own key (Settings, Voice: Brave or Tavily, kept with
//! the model keys) that service is asked first; without one, or when it fails, Jagnar's own search answers
//! (`web_find`, PLAN-SEARCH 1). The results go back to the model, which answers from them.

use serde_json::{Value, json};
use std::time::Duration;

/// One result: its title, address and a short piece of its text.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct Hit {
    pub title: String,
    pub url: String,
    pub text: String,
}

/// The services a search can use (each with the user's own key).
pub const PROVIDERS: [&str; 2] = ["brave", "tavily"];

pub(crate) fn cut(s: &str, n: usize) -> String {
    let s = s.split_whitespace().collect::<Vec<_>>().join(" ");
    if s.chars().count() <= n {
        s
    } else {
        format!("{}…", s.chars().take(n).collect::<String>())
    }
}

/// Brave's web results ("web.results": title, url, description, extra_snippets).
pub fn brave_hits(v: &Value) -> Vec<Hit> {
    v["web"]["results"]
        .as_array()
        .map(|l| {
            l.iter()
                .map(|r| {
                    let mut text = r["description"].as_str().unwrap_or("").to_string();
                    if let Some(more) = r["extra_snippets"].as_array() {
                        for m in more.iter().filter_map(Value::as_str).take(2) {
                            text.push(' ');
                            text.push_str(m);
                        }
                    }
                    Hit {
                        title: cut(r["title"].as_str().unwrap_or(""), 120),
                        url: r["url"].as_str().unwrap_or("").to_string(),
                        text: cut(&strip_tags(&text), 400),
                    }
                })
                .filter(|h| !h.url.is_empty())
                .collect()
        })
        .unwrap_or_default()
}

/// Tavily's results ("results": title, url, content), with its own short answer first when it gave one.
pub fn tavily_hits(v: &Value) -> Vec<Hit> {
    let mut out = Vec::new();
    if let Some(a) = v["answer"].as_str().filter(|a| !a.trim().is_empty()) {
        out.push(Hit {
            title: "Short answer".into(),
            url: String::new(),
            text: cut(a, 400),
        });
    }
    if let Some(l) = v["results"].as_array() {
        out.extend(
            l.iter()
                .map(|r| Hit {
                    title: cut(r["title"].as_str().unwrap_or(""), 120),
                    url: r["url"].as_str().unwrap_or("").to_string(),
                    text: cut(r["content"].as_str().unwrap_or(""), 400),
                })
                .filter(|h| !h.url.is_empty()),
        );
    }
    out
}

/// Brave marks the words it matched with <strong>: plain text for the model.
pub(crate) fn strip_tags(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut inside = false;
    for c in s.chars() {
        match c {
            '<' => inside = true,
            '>' if inside => inside = false,
            _ if !inside => out.push(c),
            _ => {}
        }
    }
    out
}

/// The results as lines for the model.
pub fn as_text(hits: &[Hit]) -> String {
    hits.iter()
        .enumerate()
        .map(|(i, h)| {
            let from = h.url.split('/').nth(2).unwrap_or("");
            format!(
                "{}. {}{}: {}",
                i + 1,
                h.title,
                if from.is_empty() {
                    String::new()
                } else {
                    format!(" ({from})")
                },
                h.text
            )
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// The results as lines with their whole addresses, for an agent that may open them.
pub fn with_addresses(hits: &[Hit]) -> String {
    hits.iter()
        .enumerate()
        .map(|(i, h)| format!("{}. {}\n   {}\n   {}", i + 1, h.title, h.url, h.text))
        .collect::<Vec<_>>()
        .join("\n")
}

fn agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(8)))
        .http_status_as_error(false)
        .build()
        .into()
}

/// The search service the user chose (Settings, Voice).
#[derive(Debug, Clone, Default)]
pub struct Service {
    /// "brave", "tavily", "searxng"; anything else is Jagnar's own search.
    pub name: String,
    /// Where the user's own SearXNG is.
    pub url: String,
}

impl Service {
    pub fn of(voice: &Value) -> Service {
        let text = |k: &str| voice[k].as_str().unwrap_or("").trim().to_string();
        Service {
            name: text("search"),
            url: text("search_url"),
        }
    }
}

/// SearXNG's results ("results": title, url, content).
pub fn searxng_hits(v: &Value) -> Vec<Hit> {
    v["results"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let url = r["url"].as_str().filter(|u| u.starts_with("http"))?;
            Some(Hit {
                title: cut(r["title"].as_str().unwrap_or(""), 120),
                url: url.to_string(),
                text: cut(r["content"].as_str().unwrap_or(""), 500),
            })
        })
        .take(8)
        .collect()
}

/// Searches through the user's own SearXNG (it may be on their home network: it is their address).
fn searxng(url: &str, query: &str, news: bool) -> Result<Vec<Hit>, String> {
    let base = url.trim().trim_end_matches('/');
    if !base.starts_with("http://") && !base.starts_with("https://") {
        return Err(
            "No SearXNG address is set (Settings, Voice): it starts with http:// or https://."
                .into(),
        );
    }
    let mut r = agent()
        .get(&format!("{base}/search"))
        .query("q", query)
        .query("format", "json")
        .query("categories", if news { "news" } else { "general" })
        .call()
        .map_err(|e| format!("Your SearXNG could not be reached: {e}"))?;
    match r.status().as_u16() {
        200..300 => {}
        403 => {
            return Err(
                "Your SearXNG refused: add json to \"formats\" under \"search\" in its settings.yml.".into(),
            );
        }
        s => return Err(format!("Your SearXNG answered {s}.")),
    }
    let text = r.body_mut().read_to_string().unwrap_or_default();
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| format!("The answer of your SearXNG could not be read: {e}"))?;
    Ok(searxng_hits(&v))
}

/// Searches the web: the user's own service first when one is set, else (or when it fails) Jagnar's own search.
pub fn find(service: &Service, query: &str, news: bool) -> Result<Vec<Hit>, String> {
    let provider = service.name.as_str();
    find_with(
        provider,
        || {
            if provider == "searxng" {
                return searxng(&service.url, query, news);
            }
            let key = crate::model_keys::get(provider).unwrap_or_default();
            search(provider, &key, query)
        },
        || crate::web_find::search(query, news),
    )
}

fn find_with(
    provider: &str,
    own_service: impl FnOnce() -> Result<Vec<Hit>, String>,
    jagnars: impl FnOnce() -> Result<Vec<Hit>, String>,
) -> Result<Vec<Hit>, String> {
    if !PROVIDERS.contains(&provider) && provider != "searxng" {
        return jagnars();
    }
    match own_service() {
        Ok(hits) => Ok(hits),
        // Both failed: why the user's own service did, they can mend that.
        Err(own) => jagnars().map_err(|_| own),
    }
}

/// Searches the web with the user's key; at most five results.
pub fn search(provider: &str, key: &str, query: &str) -> Result<Vec<Hit>, String> {
    let query = query.trim();
    if query.is_empty() {
        return Err("Nothing to search for.".into());
    }
    if key.trim().is_empty() {
        return Err("No search key is saved (Settings, Voice).".into());
    }
    let (status, text) = match provider {
        "brave" => {
            let mut r = agent()
                .get("https://api.search.brave.com/res/v1/web/search")
                .query("q", query)
                .query("count", "5")
                .header("Accept", "application/json")
                .header("X-Subscription-Token", key.trim())
                .call()
                .map_err(|e| format!("Brave Search could not be reached: {e}"))?;
            (
                r.status().as_u16(),
                r.body_mut().read_to_string().unwrap_or_default(),
            )
        }
        "tavily" => {
            let mut r = agent()
                .post("https://api.tavily.com/search")
                .header("Authorization", &format!("Bearer {}", key.trim()))
                .header("Content-Type", "application/json")
                .send(json!({"query": query, "max_results": 5, "include_answer": true}).to_string())
                .map_err(|e| format!("Tavily could not be reached: {e}"))?;
            (
                r.status().as_u16(),
                r.body_mut().read_to_string().unwrap_or_default(),
            )
        }
        other => return Err(format!("{other} is not a search service Jagnar knows.")),
    };
    if !(200..300).contains(&status) {
        let why = match status {
            401 | 403 => "the key was refused".to_string(),
            429 => "its limit is used up for now".to_string(),
            s => format!("it answered {s}"),
        };
        return Err(format!("The search did not work: {why}."));
    }
    let v: Value = serde_json::from_str(&text)
        .map_err(|e| format!("The search answer could not be read: {e}"))?;
    let hits = if provider == "brave" {
        brave_hits(&v)
    } else {
        tavily_hits(&v)
    };
    Ok(hits.into_iter().take(6).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Answers one request with `status` and `body`, and gives the request's first line.
    fn one_answer(status: &str, body: &str) -> (String, std::thread::JoinHandle<String>) {
        use std::io::{BufRead, Write};
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", l.local_addr().unwrap());
        let answer = format!(
            "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
            body.len()
        );
        let t = std::thread::spawn(move || {
            let (mut c, _) = l.accept().unwrap();
            let mut lines = std::io::BufReader::new(c.try_clone().unwrap()).lines();
            let first = lines.next().unwrap().unwrap();
            while lines.next().unwrap().unwrap() != "" {}
            c.write_all(answer.as_bytes()).unwrap();
            first
        });
        (url, t)
    }

    #[test]
    fn the_users_own_searxng_answers() {
        let body = r#"{"results": [
            {"title": "A", "url": "https://a.org/x", "content": "about a"},
            {"title": "no page", "url": "magnet:x", "content": ""}]}"#;
        let (url, asked) = one_answer("200 OK", body);
        let service = Service::of(&json!({"search": "searxng", "search_url": format!(" {url}/ ")}));
        let hits = find(&service, "solar pump", true).unwrap();
        assert_eq!(hits.len(), 1);
        assert_eq!(
            (hits[0].url.as_str(), hits[0].text.as_str()),
            ("https://a.org/x", "about a")
        );
        let line = asked.join().unwrap();
        assert!(
            line.starts_with("GET /search?q=solar") && line.contains("format=json&categories=news"),
            "{line}"
        );
        // JSON not allowed there: said with what to change; no address: said too.
        let (url, asked) = one_answer("403 Forbidden", "");
        assert!(searxng(&url, "x", false).unwrap_err().contains("formats"));
        asked.join().unwrap();
        assert!(
            searxng("", "x", false)
                .unwrap_err()
                .contains("No SearXNG address")
        );
    }

    #[test]
    fn brave_results_become_plain_hits() {
        let v = json!({"web": {"results": [
            {"title": "Dhaka weather", "url": "https://weather.example/dhaka", "description": "Sunny, <strong>24°C</strong>.",
             "extra_snippets": ["Light wind.", "Humidity 60%.", "ignored third"]},
            {"title": "No address", "description": "dropped"}
        ]}});
        let hits = brave_hits(&v);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0].text, "Sunny, 24°C. Light wind. Humidity 60%.");
        assert_eq!(
            as_text(&hits),
            "1. Dhaka weather (weather.example): Sunny, 24°C. Light wind. Humidity 60%."
        );
        assert_eq!(
            with_addresses(&hits),
            "1. Dhaka weather\n   https://weather.example/dhaka\n   Sunny, 24°C. Light wind. Humidity 60%."
        );
        assert!(brave_hits(&json!({"error": "x"})).is_empty());
    }

    #[test]
    fn tavily_results_keep_its_short_answer_first() {
        let v = json!({"answer": "It is 24 degrees.", "results": [
            {"title": "Weather", "url": "https://w.example/a", "content": "Sunny all day."}
        ]});
        let hits = tavily_hits(&v);
        assert_eq!(hits.len(), 2);
        assert_eq!(hits[0].title, "Short answer");
        assert!(
            as_text(&hits)
                .starts_with("1. Short answer: It is 24 degrees.\n2. Weather (w.example)")
        );
    }

    #[test]
    fn nothing_is_searched_without_a_key_or_words() {
        assert!(search("brave", "", "weather").is_err());
        assert!(search("brave", "k", "  ").is_err());
        assert!(search("other", "k", "weather").is_err());
    }

    #[test]
    fn the_users_service_goes_first_and_jagnars_search_answers_without_it() {
        let hit = |t: &str| {
            vec![Hit {
                title: t.into(),
                url: "https://x.example".into(),
                text: String::new(),
            }]
        };
        let title = |r: Result<Vec<Hit>, String>| r.unwrap()[0].title.clone();
        let own = || Ok(hit("own"));
        let jagnars = || Ok(hit("jagnar"));
        assert_eq!(title(find_with("brave", own, jagnars)), "own");
        assert_eq!(title(find_with("", own, jagnars)), "jagnar");
        let refused = || Err("the key was refused".to_string());
        assert_eq!(title(find_with("brave", refused, jagnars)), "jagnar");
        let down = || Err("all down".to_string());
        assert_eq!(
            find_with("brave", refused, down).unwrap_err(),
            "the key was refused"
        );
        assert_eq!(find_with("", own, down).unwrap_err(), "all down");
    }

    #[test]
    fn long_text_is_cut() {
        assert_eq!(cut("a  b\n c", 10), "a b c");
        assert_eq!(cut("abcdef", 3), "abc…");
    }
}
