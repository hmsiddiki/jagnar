use super::*;

const DDG: &str = include_str!("testdata/search/duckduckgo.html");
const WIKI: &str = include_str!("testdata/search/wikipedia.json");
const NEWS: &str = include_str!("testdata/search/google-news.xml");
const MWMBL: &str = include_str!("testdata/search/mwmbl.json");

fn source(name: &'static str, weight: f64, ask: fn(&str) -> Result<Vec<Hit>, Fail>) -> Source {
    Source {
        name,
        weight,
        news: false,
        ask,
    }
}

fn a_hit(url: &str, text: &str) -> Hit {
    Hit {
        title: url.into(),
        url: url.into(),
        text: text.into(),
    }
}

const SHORT: Duration = Duration::from_secs(5);

#[test]
fn duckduckgos_page_gives_the_real_addresses_and_plain_text() {
    let hits = duckduckgo_hits(DDG).unwrap();
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[0].title, "Borrowing - Rust By Example");
    assert_eq!(
        hits[0].url,
        "https://doc.rust-lang.org/beta/rust-by-example/scope/borrow.html"
    );
    assert!(
        hits[0]
            .text
            .starts_with("Rust By Example Borrowing Most of the time, we'd like"),
        "{}",
        hits[0].text
    );
    // An advertisement is left out; nothing found is an answer; a page we do not know is not.
    let ad = DDG.replacen(
        "result results_links ",
        "result results_links result--ad ",
        1,
    );
    assert_eq!(duckduckgo_hits(&ad).unwrap().len(), 2);
    assert_eq!(
        duckduckgo_hits("<div class=\"no-results\">No results.</div>").unwrap(),
        vec![]
    );
    assert!(matches!(
        duckduckgo_hits("<html>Are you a person?</html>"),
        Err(Fail::Refused(_))
    ));
}

#[test]
fn wikipedias_pages_come_in_its_own_order() {
    let hits = wikipedia_hits(WIKI).unwrap();
    assert_eq!(hits.len(), 3);
    assert_eq!(hits[0].title, "Rust (programming language)");
    assert!(hits[0].url.starts_with("https://en.wikipedia.org/"));
    assert!(!hits[0].text.is_empty());
    assert_eq!(wikipedia_hits(r#"{"batchcomplete":true}"#).unwrap(), vec![]);
    assert!(wikipedia_hits("<html>").is_err());
}

#[test]
fn a_news_report_says_when_and_by_whom() {
    let hits = google_news_hits(NEWS).unwrap();
    assert_eq!(hits.len(), 3);
    assert!(hits[1].title.starts_with("AUS vs BAN Cricket Scorecard"));
    assert_eq!(hits[1].text, "News, Thu, 25 Jun 2026 16:39:00. Cricinfo");
    assert_eq!(
        hits[1].url,
        "https://news.google.com/rss/articles/item1?oc=5"
    );
    assert!(google_news_hits("<html>").is_err());
}

#[test]
fn mwmbls_pieces_are_joined() {
    let hits = mwmbl_hits(MWMBL).unwrap();
    assert_eq!(hits.len(), 3);
    assert_eq!(
        hits[0].title,
        "Euler Problem 24 - help - The Rust Programming Language Forum"
    );
    assert!(hits[0].text.starts_with("Rust borrow checker: Making"));
    assert!(mwmbl_hits(r#"{"detail":"x"}"#).is_err());
}

#[test]
fn a_page_two_sources_name_comes_first_once_with_its_longest_text() {
    let merged = merge(
        vec![
            (
                1.0,
                vec![
                    a_hit("https://a.example/", "a"),
                    a_hit("https://www.b.example/page/", "b"),
                ],
            ),
            (
                0.8,
                vec![a_hit("http://b.example/page#part", "b, but longer")],
            ),
        ],
        8,
    );
    assert_eq!(merged.len(), 2);
    assert_eq!(merged[0].url, "https://www.b.example/page/");
    assert_eq!(merged[0].text, "b, but longer");
    // Two pages that differ in their path's letters or their question stay two.
    assert_ne!(
        page_key("https://x.example/A"),
        page_key("https://x.example/a")
    );
    assert_ne!(
        page_key("https://x.example/p?id=1"),
        page_key("https://x.example/p?id=2")
    );
}

#[test]
fn news_leads_only_when_news_is_asked_for() {
    let mut paper = source("Paper", 0.5, |_| {
        Ok(vec![a_hit("https://news.example/", "")])
    });
    paper.news = true;
    let web = source("Web", 1.0, |_| Ok(vec![a_hit("https://web.example/", "")]));
    let first = |news| {
        search_with(&[web, paper], &Resting::default(), "x", news, SHORT).unwrap()[0]
            .url
            .clone()
    };
    assert_eq!(first(false), "https://web.example/");
    assert_eq!(first(true), "https://news.example/");
}

#[test]
fn a_source_that_refuses_is_skipped_and_left_alone() {
    use std::sync::atomic::{AtomicUsize, Ordering};
    static ASKED: AtomicUsize = AtomicUsize::new(0);
    let refuses = source("Refuses", 1.0, |_| {
        ASKED.fetch_add(1, Ordering::SeqCst);
        Err(Fail::Refused("it refused (403)".into()))
    });
    let works = source("Works", 1.0, |_| Ok(vec![a_hit("https://w.example/", "")]));
    let resting = Resting::default();
    for _ in 0..2 {
        let hits = search_with(&[refuses, works], &resting, "x", false, SHORT).unwrap();
        assert_eq!(hits.len(), 1);
    }
    assert_eq!(ASKED.load(Ordering::SeqCst), 1);
    // Its rest over, it is asked again.
    resting.rest("Refuses", Duration::ZERO);
    search_with(&[refuses, works], &resting, "x", false, SHORT).unwrap();
    assert_eq!(ASKED.load(Ordering::SeqCst), 2);
}

#[test]
fn a_slow_source_does_not_hold_the_others_and_all_down_says_why() {
    let slow = source("Slow", 1.0, |_| {
        std::thread::sleep(Duration::from_secs(3));
        Ok(vec![])
    });
    let works = source("Works", 1.0, |_| Ok(vec![a_hit("https://w.example/", "")]));
    let limit = Duration::from_millis(300);
    let started = Instant::now();
    let hits = search_with(&[slow, works], &Resting::default(), "x", false, limit).unwrap();
    assert_eq!(hits.len(), 1);
    assert!(started.elapsed() < Duration::from_secs(2));

    let down = source("Down", 1.0, |_| {
        Err(Fail::Down("could not be reached".into()))
    });
    let resting = Resting::default();
    let e = search_with(&[slow, down], &resting, "x", false, limit).unwrap_err();
    assert_eq!(
        e,
        "The search did not work: Down: could not be reached; Slow was too slow."
    );
    // Out of reach is not a refusal: it is asked again next time.
    assert!(!resting.rests("Down"));
    // Nothing found is an answer, not a failure.
    let nothing = source("Nothing", 1.0, |_| Ok(vec![]));
    assert_eq!(
        search_with(&[nothing, down], &resting, "x", false, limit).unwrap(),
        vec![]
    );
    assert!(search_with(&[nothing], &resting, "  ", false, limit).is_err());
}

#[test]
fn entities_and_addresses_are_read() {
    assert_eq!(
        unescape("a &amp; b &#x27;c&#39; &lt;d&gt; &unknown; & e"),
        "a & b 'c' <d> &unknown; & e"
    );
    assert_eq!(percent_decode("a%2Db%E0%A6%95%zz"), "a-bক%zz");
    assert_eq!(real_address("javascript:alert(1)"), None);
    assert_eq!(
        real_address("//duckduckgo.com/l/?uddg=file%3A%2F%2F%2Fetc"),
        None
    );
}

#[test]
fn the_question_is_asked_in_the_language_of_its_script() {
    assert_eq!(language("weather in Dhaka").0, "en");
    assert_eq!(language("ঢাকার আবহাওয়া").0, "bn");
    assert_eq!(language("東京の天気").0, "ja");
}

/// The real sources, by hand: `cargo test --lib live_search -- --ignored --nocapture`.
#[test]
#[ignore = "asks the real sources"]
fn live_search() {
    for s in SOURCES {
        match (s.ask)("rust borrow checker") {
            Ok(h) => println!("{}: {} results", s.name, h.len()),
            Err(e) => println!("{}: {e:?}", s.name),
        }
    }
    for (q, news) in [("rust borrow checker", false), ("Bangladesh cricket", true)] {
        let hits = search(q, news).unwrap();
        println!("--- {q}\n{}", crate::voice_search::as_text(&hits));
        assert!(!hits.is_empty());
    }
}
