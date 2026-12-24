//! PLAN-SEARCH 4: what was searched and read, kept in Jagnar's database on this computer: the same question again is
//! answered from it for a short time (news shorter), a page read again (or its next portion) is not fetched twice, and
//! when no source answers, pages read before that hold the words do. Limited in age and size, and cleared in Settings.
//! Only what `web_read` gave comes in, so never a page of this computer or its network.

use crate::store::{Db, now};
use crate::voice_search::Hit;
use crate::web_read::Page;
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

const MINUTE: i64 = 60;
const HOUR: i64 = 60 * MINUTE;
const DAY: i64 = 24 * HOUR;
/// How long the same question is answered from here.
const FRESH: i64 = 30 * MINUTE;
const FRESH_NEWS: i64 = 5 * MINUTE;
/// How long a page is; its later portions are given from what was read longer, so they fit the first one.
const FRESH_PAGE: i64 = 2 * HOUR;
const FRESH_PORTION: i64 = DAY;
/// How long pages are kept for finding them again, and how much text in all (bytes).
const KEEP: i64 = 30 * DAY;
const MOST: i64 = 40 * 1024 * 1024;

/// The tables (database version 42).
pub const TABLES: &str = "
    CREATE TABLE IF NOT EXISTS web_searches (
        question TEXT PRIMARY KEY,
        hits TEXT NOT NULL,
        at INTEGER NOT NULL
    );
    CREATE TABLE IF NOT EXISTS web_pages (
        id INTEGER PRIMARY KEY,
        asked TEXT NOT NULL UNIQUE,
        url TEXT NOT NULL,
        title TEXT NOT NULL,
        text TEXT NOT NULL,
        size INTEGER NOT NULL,
        at INTEGER NOT NULL
    );
    CREATE VIRTUAL TABLE IF NOT EXISTS web_words USING fts5(
        title, text, content='web_pages', content_rowid='id', tokenize=\"unicode61 categories 'L* N* M* Co'\"
    );
    CREATE TRIGGER IF NOT EXISTS web_pages_in AFTER INSERT ON web_pages BEGIN
        INSERT INTO web_words(rowid, title, text) VALUES (new.id, new.title, new.text);
    END;
    CREATE TRIGGER IF NOT EXISTS web_pages_out AFTER DELETE ON web_pages BEGIN
        INSERT INTO web_words(web_words, rowid, title, text) VALUES ('delete', old.id, old.title, old.text);
    END;";

/// A search: from here when it was asked a short while ago, else through `ask`; when that fails, what was read before.
pub fn search(
    db: &Db,
    provider: &str,
    query: &str,
    news: bool,
    ask: impl FnOnce() -> Result<Vec<Hit>, String>,
) -> Result<Vec<Hit>, String> {
    search_at(db, provider, query, news, now(), ask)
}

fn search_at(
    db: &Db,
    provider: &str,
    query: &str,
    news: bool,
    at: i64,
    ask: impl FnOnce() -> Result<Vec<Hit>, String>,
) -> Result<Vec<Hit>, String> {
    let words = query.split_whitespace().collect::<Vec<_>>().join(" ");
    let question = format!("{provider}|{news}|{}", words.to_lowercase());
    let fresh = if news { FRESH_NEWS } else { FRESH };
    let kept: Option<String> = db
        .conn()
        .query_row(
            "SELECT hits FROM web_searches WHERE question = ?1 AND at > ?2 AND at <= ?3",
            params![question, at - fresh, at],
            |r| r.get(0),
        )
        .optional()
        .unwrap_or(None);
    if let Some(hits) = kept.and_then(|t| serde_json::from_str(&t).ok()) {
        return Ok(hits);
    }
    match ask() {
        Ok(hits) => {
            if !hits.is_empty() {
                // Not kept is only slower next time.
                let conn = db.conn();
                let _ = conn.execute(
                    "INSERT OR REPLACE INTO web_searches (question, hits, at) VALUES (?1, ?2, ?3)",
                    params![question, json!(hits).to_string(), at],
                );
                let _ = conn.execute(
                    "DELETE FROM web_searches WHERE at < ?1 OR at > ?2",
                    params![at - FRESH, at],
                );
            }
            Ok(hits)
        }
        Err(e) => match find_at(db, query, at) {
            hits if hits.is_empty() => Err(e),
            hits => Ok(hits),
        },
    }
}

/// Pages read before that hold all the words, the best first, each saying how old it is.
fn find_at(db: &Db, query: &str, at: i64) -> Vec<Hit> {
    let words: Vec<String> = query
        .split_whitespace()
        .map(|w| w.replace('"', ""))
        .filter(|w| w.chars().any(char::is_alphanumeric))
        .map(|w| format!("\"{w}\""))
        .collect();
    if words.is_empty() {
        return Vec::new();
    }
    let conn = db.conn();
    let found = conn
        .prepare(
            "SELECT p.title, p.url, snippet(web_words, 1, '', '', ' … ', 50), p.at
             FROM web_words JOIN web_pages p ON p.id = web_words.rowid
             WHERE web_words MATCH ?1 AND p.at > ?2 ORDER BY bm25(web_words, 4.0, 1.0) LIMIT 5",
        )
        .and_then(|mut s| {
            s.query_map(params![words.join(" "), at - KEEP], |r| {
                let text: String = r.get(2)?;
                let hours = (at - r.get::<_, i64>(3)?).max(0) / HOUR;
                let age = match hours {
                    0 => "less than an hour ago".to_string(),
                    h if h < 48 => format!("{h} h ago"),
                    h => format!("{} days ago", h / 24),
                };
                Ok(Hit {
                    title: r.get(0)?,
                    url: r.get(1)?,
                    text: crate::voice_search::cut(&format!("(Read {age}) {text}"), 400),
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        });
    found.unwrap_or_default()
}

/// A page: from here when it was read a short while ago (longer for a later portion), else through `read`.
pub fn page(
    db: &Db,
    asked: &str,
    later_portion: bool,
    read: impl FnOnce() -> Result<Page, String>,
) -> Result<Page, String> {
    page_at(db, asked, later_portion, now(), read)
}

fn page_at(
    db: &Db,
    asked: &str,
    later_portion: bool,
    at: i64,
    read: impl FnOnce() -> Result<Page, String>,
) -> Result<Page, String> {
    let fresh = if later_portion {
        FRESH_PORTION
    } else {
        FRESH_PAGE
    };
    let kept = db
        .conn()
        .query_row(
            "SELECT url, title, text FROM web_pages WHERE asked = ?1 AND at > ?2 AND at <= ?3",
            params![asked, at - fresh, at],
            |r| {
                Ok(Page {
                    url: r.get(0)?,
                    title: r.get(1)?,
                    text: r.get(2)?,
                })
            },
        )
        .optional()
        .unwrap_or(None);
    if let Some(p) = kept {
        return Ok(p);
    }
    let p = read()?;
    // A page with hardly any text may only have needed the browser: not kept, so it is tried again.
    if p.text.chars().count() >= crate::web_read::THIN {
        let _ = keep(&mut db.conn(), asked, &p, at, MOST);
    }
    Ok(p)
}

fn keep(conn: &mut Connection, asked: &str, p: &Page, at: i64, most: i64) -> rusqlite::Result<()> {
    let tx = conn.transaction()?;
    // Deleted and written anew (not replaced): only a real delete keeps the words in step.
    tx.execute("DELETE FROM web_pages WHERE asked = ?1", [asked])?;
    tx.execute(
        "INSERT INTO web_pages (asked, url, title, text, size, at) VALUES (?1, ?2, ?3, ?4, ?5, ?6)",
        params![asked, p.url, p.title, p.text, p.text.len() as i64, at],
    )?;
    tx.execute("DELETE FROM web_pages WHERE at < ?1", [at - KEEP])?;
    // Over the limit: the oldest go.
    tx.execute(
        "DELETE FROM web_pages WHERE id IN (
             SELECT id FROM (SELECT id, SUM(size) OVER (ORDER BY at DESC, id DESC) AS total FROM web_pages)
             WHERE total > ?1)",
        [most],
    )?;
    tx.commit()
}

/// How much is kept, for Settings.
pub fn info(db: &Db) -> Result<Value, String> {
    db.conn()
        .query_row(
            "SELECT (SELECT COUNT(*) FROM web_searches), COUNT(*), COALESCE(SUM(size), 0) FROM web_pages",
            [],
            |r| {
                Ok(json!({
                    "searches": r.get::<_, i64>(0)?,
                    "pages": r.get::<_, i64>(1)?,
                    "bytes": r.get::<_, i64>(2)?,
                }))
            },
        )
        .map_err(|e| e.to_string())
}

/// Forgets every search and page.
pub fn clear(db: &Db) -> Result<(), String> {
    db.conn()
        .execute_batch("BEGIN; DELETE FROM web_searches; DELETE FROM web_pages; COMMIT;")
        .map_err(|e| e.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn hit(title: &str) -> Hit {
        Hit {
            title: title.into(),
            url: format!("https://a.org/{title}"),
            text: "words".into(),
        }
    }

    fn a_page(text: &str) -> Page {
        Page {
            url: "https://a.org/x".into(),
            title: "The river".into(),
            text: format!("{text} {}", "more of it. ".repeat(30)),
        }
    }

    const NOW: i64 = 2_000_000_000;

    #[test]
    fn the_same_question_again_asks_no_source_until_it_is_old() {
        let db = Db::open_in_memory().unwrap();
        let ask = |q: &str, news: bool, at: i64, answer: Result<Vec<Hit>, String>| {
            let mut asked = false;
            let r = search_at(&db, "", q, news, at, || {
                asked = true;
                answer
            });
            (asked, r)
        };
        assert!(ask("Rust  Book", false, NOW, Ok(vec![hit("one")])).0);
        let (asked, r) = ask("rust book", false, NOW + FRESH - 1, Err("down".into()));
        assert_eq!((asked, r), (false, Ok(vec![hit("one")])));
        // As news it is another question; and old, it is asked again.
        assert!(ask("rust book", true, NOW, Ok(vec![hit("new")])).0);
        assert!(ask("rust book", true, NOW + FRESH_NEWS, Ok(vec![hit("new")])).0);
        assert!(ask("rust book", false, NOW + FRESH, Ok(vec![])).0);
        // Nothing found is not kept.
        assert!(ask("rust book", false, NOW + FRESH, Ok(vec![hit("two")])).0);
    }

    #[test]
    fn a_page_is_read_once_and_its_later_portions_fit() {
        let db = Db::open_in_memory().unwrap();
        let get = |later: bool, at: i64, text: &str| {
            page_at(&db, "https://a.org/x", later, at, || Ok(a_page(text)))
                .unwrap()
                .text
                .split(' ')
                .next()
                .unwrap()
                .to_string()
        };
        assert_eq!(get(false, NOW, "first"), "first");
        assert_eq!(get(false, NOW + FRESH_PAGE - 1, "second"), "first");
        assert_eq!(get(true, NOW + FRESH_PAGE + 1, "second"), "first");
        assert_eq!(get(false, NOW + FRESH_PAGE + 1, "second"), "second");
        // A failed read is told, and hardly any text is not kept.
        assert!(page_at(&db, "https://b.org", false, NOW, || Err("no".into())).is_err());
        let thin = Page {
            text: "Loading".into(),
            ..a_page("")
        };
        page_at(&db, "https://c.org", false, NOW, || Ok(thin)).unwrap();
        assert_eq!(info(&db).unwrap()["pages"], 1);
    }

    #[test]
    fn with_no_source_the_pages_read_before_answer() {
        let db = Db::open_in_memory().unwrap();
        let down = |q: &str, at: i64| search_at(&db, "", q, false, at, || Err("down".into()));
        assert_eq!(down("river level", NOW), Err("down".into()));
        let read = |asked: &str, text: &str| {
            page_at(&db, asked, false, NOW, || Ok(a_page(text))).unwrap();
        };
        read("https://a.org/x", "The level rose \"two\" metres");
        read("https://a.org/y", "ঢাকার আবহাওয়া আজ");
        let hits = down("River LEVEL \"two", NOW + 3 * HOUR).unwrap();
        assert_eq!(hits.len(), 1);
        assert!(hits[0].text.starts_with("(Read 3 h ago) ") && hits[0].text.contains("level rose"));
        assert_eq!(down("আবহাওয়া", NOW).unwrap().len(), 1);
        for none in ["glacier", "\" ' (", "river NOT level) OR"] {
            assert!(down(none, NOW).is_err(), "{none}");
        }
        // Read anew: the old words are gone.
        page_at(&db, "https://a.org/x", false, NOW + DAY, || {
            Ok(a_page("It fell"))
        })
        .unwrap();
        assert!(down("rose", NOW + DAY).is_err());
        assert!(down("fell", NOW + DAY).is_ok());
    }

    #[test]
    fn old_pages_and_those_over_the_limit_go_and_clear_empties_it() {
        let db = Db::open_in_memory().unwrap();
        let p = a_page("text");
        let size = p.text.len() as i64;
        let put =
            |asked: &str, at: i64, most: i64| keep(&mut db.conn(), asked, &p, at, most).unwrap();
        let left = || -> Vec<String> {
            db.conn()
                .prepare("SELECT asked FROM web_pages ORDER BY asked")
                .unwrap()
                .query_map([], |r| r.get(0))
                .unwrap()
                .map(Result::unwrap)
                .collect()
        };
        put("a", NOW - KEEP - 1, MOST);
        put("b", NOW - 2, MOST);
        put("c", NOW - 1, MOST);
        assert_eq!(left(), ["a", "b", "c"]);
        put("d", NOW, MOST);
        assert_eq!(left(), ["b", "c", "d"]);
        put("e", NOW + 1, 2 * size);
        assert_eq!(left(), ["d", "e"]);
        search_at(&db, "", "q", false, NOW, || Ok(vec![hit("one")])).unwrap();
        assert_eq!(
            info(&db).unwrap(),
            json!({"searches": 1, "pages": 2, "bytes": 2 * size})
        );
        clear(&db).unwrap();
        assert_eq!(
            info(&db).unwrap(),
            json!({"searches": 0, "pages": 0, "bytes": 0})
        );
        assert!(find_at(&db, "text", NOW).is_empty());
    }
}
