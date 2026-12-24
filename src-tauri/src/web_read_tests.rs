use super::*;
use std::io::Write;
use std::net::{SocketAddr, TcpListener};
use std::sync::Arc;

const STORY: &str = "The river rose two metres in the night, and the people of the lower town moved their boats and their animals to the hill before the morning came. Nobody was hurt, the council said, and the bridge to the market is open again since noon for carts and people on foot. ";

fn page(body: &str) -> String {
    format!(
        "<!DOCTYPE html><html><head><title>River &amp; town</title><style>p{{}}</style></head><body>{body}</body></html>"
    )
}

#[test]
fn a_page_gives_its_text_without_menus_scripts_and_advertisements() {
    let html = page(&format!(
        r#"<header class="top"><a href="/">Home</a><nav><a>News</a></nav></header>
        <div class="cookie-banner">We use cookies</div>
        <div class="col ads" data-x="a>b">Buy shoes<div>now</div></div>
        <article><header><h1>The river rose</h1><p>By A. Writer</p></header>
        <p>{STORY}</p><p>A &lt;b&gt; and 5 < 6.</p><script>var x = "<p>hidden</p>";</script>
        <ul><li>One</li><li>Two</li></ul><table><tr><th>Day</th><th>Level</th></tr><tr><td>Mon</td><td>2 m</td></tr></table>
        <pre>fn a() {{
    b();
}}</pre><span class="mw-editsection">[edit]</span><!-- a note --></article>
        <aside>Most read</aside><footer>Imprint</footer>"#
    ));
    let (title, text) = article(&html);
    assert_eq!(title, "River & town");
    assert!(
        text.starts_with("# The river rose\nBy A. Writer\nThe river rose two"),
        "{text}"
    );
    for has in [
        "A <b> and 5 < 6.",
        "- One\n- Two",
        "Day | Level\nMon | 2 m",
        "fn a() {\n    b();\n}",
    ] {
        assert!(text.contains(has), "{has}: {text}");
    }
    for not in [
        "Home",
        "News",
        "cookies",
        "shoes",
        "now",
        "hidden",
        "edit",
        "a note",
        "Most read",
        "Imprint",
        "River & town",
    ] {
        assert!(!text.contains(not), "{not}: {text}");
    }
}

#[test]
fn a_box_around_the_whole_page_is_not_left_out() {
    let (_, text) = article(&page(&format!(
        "<form id=f><div class='sidebar'><p>{STORY}</p></div></form>"
    )));
    assert!(text.contains("The river rose"), "{text}");
}

#[test]
fn a_menu_with_no_name_goes_and_a_page_of_links_stays() {
    let links = "<ul><li><a>Sport</a></li><li><a>Money</a></li><li><a>World</a></li><li><a>Arts</a></li></ul>";
    let (_, text) = article(&page(&format!("{links}<p>{STORY}</p>")));
    assert!(!text.contains("Money") && text.contains("river"), "{text}");
    let short = links.replace("Money", "中文");
    let (_, text) = article(&page(&format!("{short}<p>{STORY} 5&deg; &bull;</p>")));
    assert!(!text.contains("中文") && text.ends_with("5° •"), "{text}");
    let (_, text) = article(&page(links));
    assert_eq!(text, "- Sport\n- Money\n- World\n- Arts");
}

#[test]
fn broken_pages_are_read_as_far_as_they_go_and_quickly() {
    assert_eq!(article("<p>One<p>Two <b").1, "One\nTwo");
    assert_eq!(article("<nav>Menu <p>Text").1, "Menu\nText");
    assert_eq!(article("a < b, é <é> ü").1, "a < b, é <é> ü");
    assert_eq!(article("").1, "");
    let began = Instant::now();
    article(&"<nav><script><div class=ad>x".repeat(100_000));
    article(&"<a href=\"".repeat(300_000));
    article(&"<title".repeat(500_000));
    assert!(
        began.elapsed() < Duration::from_secs(20),
        "{:?}",
        began.elapsed()
    );
}

#[test]
fn older_letter_sets_are_read() {
    assert_eq!(decode(b"caf\xe9", "text/html; charset=ISO-8859-1"), "café");
    assert_eq!(
        decode(b"<meta charset=\"windows-1251\">\xcc\xe8\xf0", "text/html"),
        "<meta charset=\"windows-1251\">Мир"
    );
    assert_eq!(decode("ঢাকা".as_bytes(), ""), "ঢাকা");
}

#[test]
fn only_web_addresses_are_taken() {
    assert_eq!(
        address(" https://a.org/ঢ a#part ").unwrap(),
        "https://a.org/%E0%A6%A2%20a"
    );
    for bad in [
        "file:///etc/passwd",
        "ftp://a.org",
        "a.org",
        "javascript:1",
        "",
    ] {
        assert!(address(bad).is_err(), "{bad}");
    }
}

/// A small web server: what it answers for each path.
fn serve(answer: impl Fn(&str) -> String + Send + 'static) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    std::thread::spawn(move || {
        for mut s in l.incoming().flatten() {
            let mut buf = [0u8; 4096];
            let n = s.read(&mut buf).unwrap_or(0);
            let head = String::from_utf8_lossy(&buf[..n]).into_owned();
            let path = head.split(' ').nth(1).unwrap_or("/").to_string();
            let _ = s.write_all(answer(&path).as_bytes());
        }
    });
    port
}

fn ok(kind: &str, body: &str) -> String {
    format!(
        "HTTP/1.1 200 OK\r\nContent-Type: {kind}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )
}

fn only(port: u16) -> Allow {
    Arc::new(move |a: SocketAddr| a.port() == port)
}

#[test]
fn addresses_of_this_computer_and_its_network_are_refused_also_after_a_redirect() {
    let secret = serve(|_| ok("text/plain", "secret"));
    for host in [
        "127.0.0.1",
        "localhost",
        "2130706433",
        "[::1]",
        "[::ffff:127.0.0.1]",
    ] {
        let e = read(&format!("http://{host}:{secret}/")).unwrap_err();
        assert!(!e.contains("secret"), "{e}");
    }
    let e = read(&format!("http://127.0.0.1:{secret}/")).unwrap_err();
    assert!(e.contains("is not opened: it is on this computer"), "{e}");
    let start = serve(move |path| {
        if path == "/page" {
            return ok(
                "text/html; charset=utf-8",
                &page(&format!("<p>{STORY}</p>")),
            );
        }
        let to = if path == "/in" {
            format!("http://127.0.0.1:{secret}/")
        } else {
            "/page".into()
        };
        format!(
            "HTTP/1.1 302 Found\r\nLocation: {to}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
        )
    });
    let get = |path: &str| {
        read_with(
            &format!("http://127.0.0.1:{start}{path}"),
            &only(start),
            LIMIT,
            false,
        )
    };
    let e = get("/in").unwrap_err();
    assert!(e.contains("is not opened"), "{e}");
    let p = get("/good").unwrap();
    assert_eq!(p.url, format!("http://127.0.0.1:{start}/page"));
    assert!(p.text.starts_with("The river rose"));
}

#[test]
fn files_refusals_and_empty_pages_say_so() {
    let port = serve(|path| match path {
        "/pdf" => ok("application/pdf", "%PDF"),
        "/json" => ok("application/json", "{\"a\": 1}"),
        "/empty" => ok("text/html", "<html></html>"),
        _ => "HTTP/1.1 403 Forbidden\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".into(),
    });
    let get = |path: &str| {
        read_with(
            &format!("http://127.0.0.1:{port}{path}"),
            &only(port),
            LIMIT,
            false,
        )
    };
    assert!(
        get("/pdf")
            .unwrap_err()
            .contains("is a file (application/pdf)")
    );
    assert_eq!(get("/json").unwrap().text, "{\"a\": 1}");
    assert!(get("/empty").unwrap_err().contains("no text"));
    assert!(get("/no").unwrap_err().contains("answered 403"));
}

#[test]
fn a_long_page_comes_in_portions() {
    let p = Page {
        url: "u".into(),
        title: "t".into(),
        text: "é".repeat(PORTION + 5),
    };
    let first = portion(&p, 0);
    assert_eq!(first["next"], PORTION);
    assert_eq!(first["text"].as_str().unwrap().chars().count(), PORTION);
    let last = portion(&p, PORTION);
    assert_eq!(
        (last["text"].as_str().unwrap(), last["next"].is_null()),
        ("ééééé", true)
    );
    assert_eq!(portion(&p, usize::MAX)["text"], "");
}

/// In a real browser when one is installed (skipped otherwise): the page's script writes its text, and tries to
/// fetch from another server of this computer, which the door refuses.
#[test]
fn a_page_that_needs_its_scripts_is_read_in_the_browser_which_cannot_reach_inside() {
    if crate::browser::find_browser().is_none() {
        return;
    }
    let asked = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let seen = asked.clone();
    let secret = serve(move |_| {
        seen.store(true, std::sync::atomic::Ordering::Relaxed);
        ok("text/plain", "secret")
            .replace("Connection", "Access-Control-Allow-Origin: *\r\nConnection")
    });
    let port = serve(move |_| {
        ok(
            "text/html",
            &page(&format!(
                r#"<div id="app"></div><script>
            const say = (t) => document.getElementById('app').innerHTML += '<p>' + t + '</p>';
            say("{STORY}");
            fetch("http://127.0.0.1:{secret}/").then((r) => r.text()).then(say, () => say("kept out"));
            </script>"#
            )),
        )
    });
    let p = read_with(
        &format!("http://127.0.0.1:{port}/"),
        &only(port),
        LIMIT,
        true,
    )
    .unwrap();
    assert!(p.text.contains("The river rose"), "{}", p.text);
    assert!(!p.text.contains("secret"), "{}", p.text);
    assert!(!asked.load(std::sync::atomic::Ordering::Relaxed));
}

/// Real pages, by hand: `cargo test --lib live_read -- --ignored --nocapture`.
#[test]
#[ignore = "reads real pages"]
fn live_read() {
    for u in [
        "https://en.wikipedia.org/wiki/Padma_River",
        "https://doc.rust-lang.org/book/ch04-01-what-is-ownership.html",
        "https://www.bbc.com/news",
        "https://react.dev/learn",
        "https://bn.wikipedia.org/wiki/ঢাকা",
        "https://news.ycombinator.com/",
        "https://www.thedailystar.net/",
    ] {
        let began = Instant::now();
        match read(u) {
            Ok(p) => println!(
                "=== {u} ({} chars, {:?})\n{}\n{}\n...",
                p.text.chars().count(),
                began.elapsed(),
                p.title,
                p.text.chars().take(700).collect::<String>()
            ),
            Err(e) => println!("=== {u}: {e}"),
        }
    }
}
