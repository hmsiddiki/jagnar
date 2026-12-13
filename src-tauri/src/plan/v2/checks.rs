//! The check kinds the runner runs itself (docs/RUNNER-V2.md section 5): command, tests, file, url, db (read-only,
//! on a copy or scratch database only), page (through the headless test browser) and eyes (to the review list).
//! Every result goes into its `v2_checks` row with the output's tail, and into the timeline. A check in words only
//! (nothing runnable named) is not passed or failed: the start form turns it into a runnable one.

use super::commands;
use super::db::{self, Check, Res};
use crate::store::Db;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// How much of a check's output is kept (its tail).
pub const TAIL_CHARS: usize = 4000;

/// One check's result. `ok` None: not a pass or fail (eyes go to the review list; words are not runnable).
#[derive(Clone, Debug, PartialEq)]
pub struct Outcome {
    pub ok: Option<bool>,
    pub output: String,
    /// For a `tests` check: how many ran and failed, when the count could be read (step 8).
    pub count: Option<(u64, u64)>,
}

impl Outcome {
    fn pass(output: impl Into<String>) -> Outcome {
        Outcome {
            ok: Some(true),
            output: output.into(),
            count: None,
        }
    }
    fn fail(output: impl Into<String>) -> Outcome {
        Outcome {
            ok: Some(false),
            output: output.into(),
            count: None,
        }
    }
    fn none(output: impl Into<String>) -> Outcome {
        Outcome {
            ok: None,
            output: output.into(),
            count: None,
        }
    }
}

/// Reads a page in the headless test browser (a fake in tests).
pub trait PageReader {
    /// The page's visible text and the page's errors (console errors, failed loads).
    fn read(&mut self, url: &str) -> Result<(String, Vec<String>), String>;
}

/// The real one: Jagnar's own headless browser, its own empty profile.
pub struct HeadlessPage(Option<crate::browser::Browser>);

impl HeadlessPage {
    pub fn new() -> HeadlessPage {
        HeadlessPage(None)
    }
}

impl Default for HeadlessPage {
    fn default() -> Self {
        Self::new()
    }
}

impl PageReader for HeadlessPage {
    fn read(&mut self, url: &str) -> Result<(String, Vec<String>), String> {
        if self.0.is_none() {
            self.0 = Some(crate::browser::Browser::launch()?);
        }
        let b = self.0.as_mut().unwrap();
        b.open(url)?;
        let text = b.eval("document.body ? document.body.innerText : ''")?;
        let errors = b.problems.lines(50);
        Ok((text.as_str().unwrap_or("").to_string(), errors))
    }
}

/// Where and how checks run.
pub struct Env<'a> {
    /// The project folder (or its copy).
    pub root: PathBuf,
    /// Values the commands get in their environment (the project's secrets); never written to output.
    pub vars: Vec<(String, String)>,
    pub timeout: Duration,
    pub page: Option<&'a mut dyn PageReader>,
    /// Copy-first runs: check addresses under the first of each pair go under the second (`copysite.rs`).
    pub urls: Vec<(String, String)>,
}

impl<'a> Env<'a> {
    pub fn new(root: &Path) -> Env<'a> {
        Env {
            root: root.to_path_buf(),
            vars: Vec::new(),
            timeout: Duration::from_secs(30 * 60),
            page: None,
            urls: Vec::new(),
        }
    }

    /// A url or page check's spec with its address moved to the run's copy, or a command check's command with the
    /// addresses in it moved (F49) (None: nothing to move).
    fn moved(&self, kind: &str, spec: &Value) -> Option<Value> {
        if matches!(kind, "command" | "tests") {
            let c = spec["command"].as_str()?;
            let to = super::copysite::rewrite_text(&self.urls, c);
            if to == c {
                return None;
            }
            let mut spec = spec.clone();
            spec["command"] = json!(to);
            return Some(spec);
        }
        let u = spec["url"].as_str()?;
        let to = super::copysite::rewrite(&self.urls, u);
        if !matches!(kind, "url" | "page") || to == u {
            return None;
        }
        let mut spec = spec.clone();
        spec["url"] = json!(to);
        Some(spec)
    }
}

/// The tail of a text, at most `max` characters, cut at a line start when it can.
pub fn tail(text: &str, max: usize) -> String {
    let n = text.chars().count();
    if n <= max {
        return text.to_string();
    }
    let cut: String = text.chars().skip(n - max).collect();
    match cut.find('\n') {
        Some(i) if i < cut.len() / 2 => format!("…{}", &cut[i..]),
        _ => format!("…{cut}"),
    }
}

/// Values of the project's secrets are never shown: each is replaced by its name.
pub fn hide(text: &str, vars: &[(String, String)]) -> String {
    let mut t = text.to_string();
    for (k, v) in vars {
        if v.len() >= 6 {
            t = t.replace(v.as_str(), &format!("${k}"));
        }
    }
    t
}

/// Runs a check by its kind and spec.
pub fn run_spec(kind: &str, spec: &Value, env: &mut Env) -> Outcome {
    let moved = env.moved(kind, spec);
    let spec = moved.as_ref().unwrap_or(spec);
    let s = |k: &str| spec[k].as_str().unwrap_or("").trim().to_string();
    match kind {
        "command" | "tests" => {
            let command = s("command");
            if command.is_empty() {
                return Outcome::fail("no command given");
            }
            let r = match crate::checks::run_with_env(&env.root, &command, env.timeout, &env.vars) {
                Ok(r) => r,
                Err(e) => return Outcome::fail(format!("could not run `{command}`: {e}")),
            };
            let mut out = r.output.clone();
            let mut ok = r.ok;
            if r.timed_out {
                out.push_str(&format!("\n(stopped after {} s)", env.timeout.as_secs()));
            }
            let want = s("contains");
            if ok && !want.is_empty() && !r.output.contains(&want) {
                ok = false;
                out.push_str(&format!("\n(the output does not contain \"{want}\")"));
            }
            let mut o = Outcome {
                ok: Some(ok),
                output: out,
                count: None,
            };
            if kind == "tests" {
                super::testcount::judge(&command, spec, &r.output, &mut o);
            }
            o
        }
        "file" => {
            let p = s("path");
            if p.is_empty() {
                return Outcome::fail("no file given");
            }
            let path = if Path::new(&p).is_absolute() {
                PathBuf::from(&p)
            } else {
                env.root.join(&p)
            };
            let want_exists = spec["exists"].as_bool().unwrap_or(true);
            let exists = path.exists();
            if exists != want_exists {
                return Outcome::fail(if exists {
                    format!("{p} exists")
                } else {
                    format!("{p} does not exist")
                });
            }
            let want = s("contains");
            if exists && !want.is_empty() {
                let text = std::fs::read_to_string(&path).unwrap_or_default();
                if !text.contains(&want) {
                    return Outcome::fail(format!("{p} does not contain \"{want}\""));
                }
                return Outcome::pass(format!("{p} contains \"{want}\""));
            }
            Outcome::pass(if exists {
                format!("{p} exists")
            } else {
                format!("{p} is gone")
            })
        }
        "url" => url(spec),
        "db" => database(spec, env),
        "page" => {
            let u = s("url");
            let Some(reader) = env.page.as_deref_mut() else {
                return Outcome::fail("no test browser here");
            };
            match reader.read(&u) {
                Err(e) => Outcome::fail(format!("{u}: {e}")),
                Ok((text, errors)) => {
                    let want = s("contains");
                    if !want.is_empty() && !text.contains(&want) {
                        return Outcome::fail(format!(
                            "{u} does not show \"{want}\"\n{}",
                            tail(&text, 600)
                        ));
                    }
                    let gone = s("not_contains");
                    if !gone.is_empty() && text.contains(&gone) {
                        return Outcome::fail(format!("{u} still shows \"{gone}\""));
                    }
                    if spec["no_errors"].as_bool().unwrap_or(true) && !errors.is_empty() {
                        return Outcome::fail(format!(
                            "{u} has page errors:\n{}",
                            errors.join("\n")
                        ));
                    }
                    Outcome::pass(format!("{u} shows what it should"))
                }
            }
        }
        "eyes" => Outcome::none(format!("to the review list: {}", s("text"))),
        _ => Outcome::none(format!("not runnable (words only): {}", s("text"))),
    }
}

fn url(spec: &Value) -> Outcome {
    let s = |k: &str| spec[k].as_str().unwrap_or("").trim().to_string();
    let u = s("url");
    if u.is_empty() {
        return Outcome::fail("no address given");
    }
    let method = spec["method"].as_str().unwrap_or("GET").to_uppercase();
    let want_status = spec["status"].as_u64().unwrap_or(200) as u16;
    let agent = ureq::Agent::new_with_config(
        ureq::Agent::config_builder()
            .tls_config(
                ureq::tls::TlsConfig::builder()
                    .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                    .build(),
            )
            .http_status_as_error(false)
            .timeout_global(Some(Duration::from_secs(60)))
            .build(),
    );
    let res = match method.as_str() {
        "HEAD" => agent.head(&u).call(),
        "GET" => agent.get(&u).call(),
        // A url check reads; a change is never made by a check.
        m => return Outcome::fail(format!("a url check only reads (GET or HEAD), not {m}")),
    };
    let mut res = match res {
        Ok(r) => r,
        Err(e) => return Outcome::fail(format!("{method} {u}: {e}")),
    };
    let status = res.status().as_u16();
    let body = if method == "GET" {
        res.body_mut().read_to_string().unwrap_or_default()
    } else {
        String::new()
    };
    if status != want_status {
        return Outcome::fail(format!(
            "{method} {u}: status {status}, wanted {want_status}\n{}",
            tail(&body, 600)
        ));
    }
    let want = s("contains");
    if !want.is_empty() && !body.contains(&want) {
        return Outcome::fail(format!(
            "{method} {u}: status {status}, but no \"{want}\"\n{}",
            tail(&body, 600)
        ));
    }
    Outcome::pass(format!(
        "{method} {u}: status {status}{}",
        if want.is_empty() {
            String::new()
        } else {
            format!(", has \"{want}\"")
        }
    ))
}

/// A read-only query on a copy or scratch database: SQLite directly (opened read-only), MySQL/MariaDB and Postgres
/// through their command line. A query that would change something is refused, and so is a real database.
fn database(spec: &Value, env: &mut Env) -> Outcome {
    let s = |k: &str| spec[k].as_str().unwrap_or("").trim().to_string();
    let query = s("query");
    let name = s("db");
    let engine = s("engine").to_lowercase();
    if query.is_empty() || name.is_empty() {
        return Outcome::fail("a db check needs a database and a query");
    }
    if commands::sql_action(&query) != commands::Action::Read {
        return Outcome::fail(format!(
            "a db check only reads; this query changes something: {query}"
        ));
    }
    let scratch = spec["scratch"].as_bool().unwrap_or(false)
        || ["test", "scratch", "copy", "tmp", "temp", "dev"]
            .iter()
            .any(|w| name.to_lowercase().contains(w));
    let rows: Result<Vec<String>, String> = if engine == "sqlite"
        || name.ends_with(".db")
        || name.ends_with(".sqlite")
    {
        let p = if Path::new(&name).is_absolute() {
            PathBuf::from(&name)
        } else {
            env.root.join(&name)
        };
        let inside = p.starts_with(&env.root)
            || p.starts_with(std::env::temp_dir())
            || p.starts_with("/tmp");
        if !(scratch || inside) {
            return Outcome::fail(format!("{name} is not a copy or scratch database"));
        }
        sqlite_rows(&p, &query)
    } else {
        if !scratch {
            return Outcome::fail(format!("{name} is not a copy or scratch database"));
        }
        let host = s("host");
        let hostarg = if host.is_empty() {
            String::new()
        } else {
            format!(" -h {host}")
        };
        let q = query.replace('\'', "'\\''");
        let command = if engine == "postgres" || engine == "psql" {
            format!("psql{hostarg} -At -d {name} -c '{q}'")
        } else {
            format!("mysql{hostarg} -N -B -e '{q}' {name}")
        };
        match crate::checks::run_with_env(&env.root, &command, Duration::from_secs(120), &env.vars)
        {
            Ok(r) if r.ok => Ok(r
                .output
                .lines()
                .map(str::to_string)
                .filter(|l| !l.trim().is_empty())
                .collect()),
            Ok(r) => Err(tail(&r.output, 600)),
            Err(e) => Err(e),
        }
    };
    let rows = match rows {
        Ok(r) => r,
        Err(e) => return Outcome::fail(format!("{query}: {e}")),
    };
    let shown = tail(&rows.join("\n"), 600);
    if let Some(min) = spec["min_rows"].as_u64()
        && (rows.len() as u64) < min
    {
        return Outcome::fail(format!(
            "{query}: {} rows, wanted at least {min}\n{shown}",
            rows.len()
        ));
    }
    let want = s("contains");
    if !want.is_empty() && !rows.iter().any(|r| r.contains(&want)) {
        return Outcome::fail(format!("{query}: no row has \"{want}\"\n{shown}"));
    }
    if let Some(eq) = spec.get("equals").filter(|v| !v.is_null()) {
        let first = rows.first().cloned().unwrap_or_default();
        let want = eq
            .as_str()
            .map(str::to_string)
            .unwrap_or_else(|| eq.to_string());
        if first.trim() != want.trim() {
            return Outcome::fail(format!("{query}: gave {first}, wanted {want}"));
        }
    }
    Outcome::pass(format!("{query}: {} rows\n{shown}", rows.len()))
}

fn sqlite_rows(path: &Path, query: &str) -> Result<Vec<String>, String> {
    use rusqlite::{Connection, OpenFlags, types::ValueRef};
    let c = Connection::open_with_flags(path, OpenFlags::SQLITE_OPEN_READ_ONLY)
        .map_err(|e| e.to_string())?;
    let mut q = c.prepare(query).map_err(|e| e.to_string())?;
    let n = q.column_count();
    let mut rows = q.query([]).map_err(|e| e.to_string())?;
    let mut out = Vec::new();
    while let Some(r) = rows.next().map_err(|e| e.to_string())? {
        let mut cells = Vec::new();
        for i in 0..n {
            cells.push(match r.get_ref(i).map_err(|e| e.to_string())? {
                ValueRef::Null => "NULL".to_string(),
                ValueRef::Integer(v) => v.to_string(),
                ValueRef::Real(v) => v.to_string(),
                ValueRef::Text(t) => String::from_utf8_lossy(t).to_string(),
                ValueRef::Blob(b) => format!("({} bytes)", b.len()),
            });
        }
        out.push(cells.join("\t"));
    }
    Ok(out)
}

/// Runs one stored check, keeps its result in its row (pass or fail only) and puts one line in the timeline.
/// A check that sends something real on every run (`"once": true`, from the start form) and passed earlier in this
/// run is not run again: its pass is kept, so the message, email or order goes out once (bank b10).
pub fn run_check(db: &Db, check: &Check, run_id: Option<&str>, env: &mut Env) -> Res<Outcome> {
    if check.spec["once"].as_bool() == Some(true)
        && let Some(run) = run_id
        && db::timeline(db, check.plan_id, 0)?.iter().any(|e| {
            e.event == "check_passed"
                && e.run_id.as_deref() == Some(run)
                && e.data["check_id"].as_i64() == Some(check.id)
        })
    {
        let words = super::view::check_words(check);
        db::timeline_add(
            db,
            check.plan_id,
            run_id,
            check.step_id,
            "runner",
            "check_kept",
            &format!("{words}: passed earlier in this run; it sends, so it runs once"),
            &json!({"check_id": check.id}),
        )?;
        return Ok(Outcome::pass(format!(
            "passed earlier in this run; it sends something real, so it runs once\n{}",
            check.last_output
        )));
    }
    let mut o = run_spec(&check.kind, &check.spec, env);
    o.output = tail(&hide(&o.output, &env.vars), TAIL_CHARS);
    if let Some(ok) = o.ok {
        db::check_set_result(db, check.id, ok, &o.output)?;
    }
    let words = super::view::check_words(check);
    let (event, reason) = match o.ok {
        Some(true) => ("check_passed", words.clone()),
        Some(false) => ("check_failed", words.clone()),
        None if check.kind == "eyes" => ("review_list", words.clone()),
        None => ("check_not_runnable", words.clone()),
    };
    let mut data = json!({"check_id": check.id, "kind": check.kind, "tail": tail(&o.output, 600)});
    if let Some(moved) = env.moved(&check.kind, &check.spec) {
        data["url_for_copy"] = moved["url"].clone();
    }
    if let Some((ran, failed)) = o.count {
        data["ran"] = json!(ran);
        data["failed"] = json!(failed);
    } else if check.kind == "tests" && o.ok.is_some() {
        data["count_not_read"] = json!(true);
    }
    db::timeline_add(
        db,
        check.plan_id,
        run_id,
        check.step_id,
        "runner",
        event,
        &reason,
        &data,
    )?;
    Ok(o)
}

/// Runs every check of a step (or the plan's own with `None`); true when every runnable one passed.
pub fn run_all(
    db: &Db,
    plan_id: i64,
    step_id: Option<i64>,
    run_id: Option<&str>,
    env: &mut Env,
) -> Res<(bool, Vec<(Check, Outcome)>)> {
    let mut all_ok = true;
    let mut out = Vec::new();
    for c in db::checks(db, plan_id, step_id)? {
        let o = run_check(db, &c, run_id, env)?;
        if o.ok == Some(false) {
            all_ok = false;
        }
        out.push((c, o));
    }
    Ok((all_ok, out))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::plan::v2::db::{NewStep, check_add, plan_open, step_add, timeline};
    use std::io::{Read as _, Write as _};

    struct FakePage(String, Vec<String>);
    impl PageReader for FakePage {
        fn read(&mut self, _url: &str) -> Result<(String, Vec<String>), String> {
            Ok((self.0.clone(), self.1.clone()))
        }
    }

    /// A one-shot local HTTP server answering every request with `status` and `body`.
    fn serve(status: u16, body: &'static str) -> String {
        let l = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let addr = l.local_addr().unwrap();
        std::thread::spawn(move || {
            for s in l.incoming().take(4) {
                let Ok(mut s) = s else { continue };
                let mut buf = [0u8; 2048];
                let _ = s.read(&mut buf);
                let _ = write!(
                    s,
                    "HTTP/1.1 {status} X\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                    body.len()
                );
            }
        });
        format!("http://{addr}/page")
    }

    #[test]
    fn command_file_and_url_checks() {
        let dir = tempfile::tempdir().unwrap();
        let mut env = Env::new(dir.path());
        assert_eq!(
            run_spec("command", &json!({"command": "echo hello"}), &mut env).ok,
            Some(true)
        );
        assert_eq!(
            run_spec("command", &json!({"command": "exit 3"}), &mut env).ok,
            Some(false)
        );
        assert_eq!(
            run_spec(
                "command",
                &json!({"command": "echo hello", "contains": "bye"}),
                &mut env
            )
            .ok,
            Some(false)
        );
        std::fs::write(dir.path().join("a.txt"), "saved values").unwrap();
        assert_eq!(
            run_spec(
                "file",
                &json!({"path": "a.txt", "contains": "saved"}),
                &mut env
            )
            .ok,
            Some(true)
        );
        assert_eq!(
            run_spec("file", &json!({"path": "b.txt"}), &mut env).ok,
            Some(false)
        );
        assert_eq!(
            run_spec("file", &json!({"path": "b.txt", "exists": false}), &mut env).ok,
            Some(true)
        );
        let u = serve(200, "<h1>Saved values</h1>");
        assert_eq!(
            run_spec(
                "url",
                &json!({"url": u, "contains": "Saved values"}),
                &mut env
            )
            .ok,
            Some(true)
        );
        let u = serve(200, "<h1>Nothing</h1>");
        let o = run_spec(
            "url",
            &json!({"url": u, "contains": "Saved values"}),
            &mut env,
        );
        assert_eq!(o.ok, Some(false), "{}", o.output);
        let u = serve(500, "oops");
        let o = run_spec("url", &json!({"url": u}), &mut env);
        assert!(o.output.contains("status 500"), "{}", o.output);
        assert_eq!(
            run_spec(
                "url",
                &json!({"url": "http://x", "method": "POST"}),
                &mut env
            )
            .ok,
            Some(false)
        );
    }

    #[test]
    fn db_checks_read_only_on_scratch_only() {
        let dir = tempfile::tempdir().unwrap();
        let p = dir.path().join("test.db");
        let c = rusqlite::Connection::open(&p).unwrap();
        c.execute_batch("CREATE TABLE s (k TEXT, v TEXT); INSERT INTO s VALUES ('price', '12'), ('name', 'shop');").unwrap();
        drop(c);
        let mut env = Env::new(dir.path());
        let spec = json!({"engine": "sqlite", "db": "test.db", "query": "SELECT v FROM s WHERE k = 'price'", "equals": "12"});
        let o = run_spec("db", &spec, &mut env);
        assert_eq!(o.ok, Some(true), "{}", o.output);
        let spec =
            json!({"engine": "sqlite", "db": "test.db", "query": "SELECT * FROM s", "min_rows": 3});
        assert_eq!(run_spec("db", &spec, &mut env).ok, Some(false));
        let spec = json!({"engine": "sqlite", "db": "test.db", "query": "DELETE FROM s"});
        let o = run_spec("db", &spec, &mut env);
        assert!(o.output.contains("only reads"), "{}", o.output);
        let spec = json!({"engine": "mysql", "db": "shop_live", "query": "SELECT 1"});
        let o = run_spec("db", &spec, &mut env);
        assert!(o.output.contains("not a copy or scratch"), "{}", o.output);
        // Still there: the check never changed it.
        let c = rusqlite::Connection::open(&p).unwrap();
        let n: i64 = c
            .query_row("SELECT COUNT(*) FROM s", [], |r| r.get(0))
            .unwrap();
        assert_eq!(n, 2);
    }

    #[test]
    fn page_checks_through_the_test_browser() {
        let dir = tempfile::tempdir().unwrap();
        let mut page = FakePage("Release settings\nSaved values: 3".into(), vec![]);
        let mut env = Env::new(dir.path());
        env.page = Some(&mut page);
        assert_eq!(
            run_spec(
                "page",
                &json!({"url": "http://x/", "contains": "Saved values"}),
                &mut env
            )
            .ok,
            Some(true)
        );
        assert_eq!(
            run_spec(
                "page",
                &json!({"url": "http://x/", "not_contains": "Saved"}),
                &mut env
            )
            .ok,
            Some(false)
        );
        let mut bad = FakePage(
            "Release settings".into(),
            vec!["TypeError: x is undefined".into()],
        );
        env.page = Some(&mut bad);
        let o = run_spec("page", &json!({"url": "http://x/"}), &mut env);
        assert!(o.output.contains("TypeError"), "{}", o.output);
        env.page = None;
        assert_eq!(
            run_spec("page", &json!({"url": "http://x/"}), &mut env).ok,
            Some(false)
        );
    }

    /// Bank b10 live run (Mac, 2026-12-13): the start form said every run of `node notify.js` posts to the team chat,
    /// yet the agent's own check run and the runner's verify each ran it, and the chat got two posts. A check that
    /// sends runs once in a run: a pass from earlier in the same run is kept; a new run runs it again.
    #[test]
    fn a_check_that_sends_runs_once_in_a_run() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let p = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let s = step_add(
            &db,
            p.id,
            &NewStep {
                number: "1".into(),
                title: "One".into(),
                ..Default::default()
            },
        )
        .unwrap();
        let send = json!({"command": "echo sent >> posts.txt", "once": true});
        check_add(&db, p.id, Some(s.id), "command", &send).unwrap();
        check_add(
            &db,
            p.id,
            Some(s.id),
            "command",
            &json!({"command": "echo ran >> plain.txt"}),
        )
        .unwrap();
        let mut env = Env::new(dir.path());
        let lines = |f: &str| {
            std::fs::read_to_string(dir.path().join(f))
                .unwrap_or_default()
                .lines()
                .count()
        };
        let c = db::checks(&db, p.id, Some(s.id)).unwrap()[0].clone();
        assert_eq!(
            run_check(&db, &c, Some("run1"), &mut env).unwrap().ok,
            Some(true)
        );
        let (ok, out) = run_all(&db, p.id, Some(s.id), Some("run1"), &mut env).unwrap();
        assert!(ok);
        assert_eq!(out[0].1.ok, Some(true));
        assert!(out[0].1.output.contains("runs once"), "{}", out[0].1.output);
        assert_eq!((lines("posts.txt"), lines("plain.txt")), (1, 1));
        // A new run sends again; a failed send is never kept.
        run_all(&db, p.id, Some(s.id), Some("run2"), &mut env).unwrap();
        assert_eq!(lines("posts.txt"), 2);
        let fails = json!({"command": "echo try >> fails.txt; exit 1", "once": true});
        check_add(&db, p.id, Some(s.id), "command", &fails).unwrap();
        run_all(&db, p.id, Some(s.id), Some("run3"), &mut env).unwrap();
        run_all(&db, p.id, Some(s.id), Some("run3"), &mut env).unwrap();
        assert_eq!(lines("fails.txt"), 2);
        assert_eq!(lines("posts.txt"), 3);
    }

    #[test]
    fn results_go_to_the_row_and_the_timeline() {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let p = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let s = step_add(
            &db,
            p.id,
            &NewStep {
                number: "1".into(),
                title: "One".into(),
                ..Default::default()
            },
        )
        .unwrap();
        check_add(
            &db,
            p.id,
            Some(s.id),
            "command",
            &json!({"command": "echo token=abcdef123456; exit 0"}),
        )
        .unwrap();
        check_add(
            &db,
            p.id,
            Some(s.id),
            "command",
            &json!({"command": "exit 1"}),
        )
        .unwrap();
        check_add(
            &db,
            p.id,
            Some(s.id),
            "eyes",
            &json!({"text": "the logo looks right"}),
        )
        .unwrap();
        check_add(&db, p.id, Some(s.id), "words", &json!({"text": "it works"})).unwrap();
        let mut env = Env::new(dir.path());
        env.vars = vec![("API_TOKEN".into(), "abcdef123456".into())];
        let (ok, out) = run_all(&db, p.id, Some(s.id), Some("run1"), &mut env).unwrap();
        assert!(!ok);
        assert_eq!(
            out.iter().map(|(_, o)| o.ok).collect::<Vec<_>>(),
            vec![Some(true), Some(false), None, None]
        );
        // Secrets never shown.
        assert!(
            out[0].1.output.contains("$API_TOKEN") && !out[0].1.output.contains("abcdef123456")
        );
        let rows = db::checks(&db, p.id, Some(s.id)).unwrap();
        assert_eq!(rows[0].last_ok, Some(true));
        assert_eq!(rows[1].last_ok, Some(false));
        assert_eq!(rows[2].last_ok, None);
        let events: Vec<String> = timeline(&db, p.id, 0)
            .unwrap()
            .into_iter()
            .map(|e| e.event)
            .collect();
        assert_eq!(
            events,
            vec![
                "check_passed",
                "check_failed",
                "review_list",
                "check_not_runnable"
            ]
        );
    }

    #[test]
    fn tails_are_cut_at_a_line() {
        let long: String = (0..2000).map(|i| format!("line {i}\n")).collect();
        let t = tail(&long, 100);
        assert!(t.starts_with('…') && t.ends_with("line 1999\n") && t.chars().count() <= 101);
    }
}
