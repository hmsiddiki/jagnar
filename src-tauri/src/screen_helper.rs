//! Stage V: the screen helper. On Windows a master started at boot (Task Scheduler, start at boot) runs in session 0,
//! which has no screen: it can neither see nor use the signed-in user's desktop, even while someone is signed in. The
//! helper is Jagnar's own small process in the signed-in session (`jagnar.exe --screen-helper`, started with the
//! user's sign-in while start at boot is on). It links to the master like a window does, says it is the screen
//! helper, and does the looks (V1) and acts (V2) the master hands it. A master in the user's own session does them
//! itself and never needs it.
//!
//! Master side: [`attach`], [`ask`], [`reply`]. Helper side: [`run`].

use crate::sink::Sink;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

/// Said when a look or an act needs the helper and none is linked.
pub const NO_HELPER: &str = "This computer's Jagnar runs from the start of the computer, where it has no screen, and \
     its screen helper is not running in your signed-in session. Sign in on the computer: the helper starts with \
     your sign-in.";

/// How long one look or act may take in the helper (typing a long text takes a while).
const ANSWER_TIME: Duration = Duration::from_secs(90);

struct Helpers {
    /// The linked helper: its number and where its requests go.
    linked: Option<(u64, Sink<Value>)>,
    /// The linked helper with administrator rights (approved once): it can use every window, so it goes first.
    raised: Option<(u64, Sink<Value>)>,
    next: u64,
    waiting: BTreeMap<u64, mpsc::Sender<Result<Value, String>>>,
}

static HELPERS: Mutex<Helpers> = Mutex::new(Helpers {
    linked: None,
    raised: None,
    next: 1,
    waiting: BTreeMap::new(),
});

fn helpers() -> std::sync::MutexGuard<'static, Helpers> {
    HELPERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// A helper linked (a newer one takes over from an older one of its kind). `raised`: it runs with administrator
/// rights.
pub fn attach(sink: Sink<Value>, raised: bool) -> u64 {
    let mut h = helpers();
    let id = h.next;
    h.next += 1;
    if raised {
        h.raised = Some((id, sink));
    } else {
        h.linked = Some((id, sink));
    }
    id
}

pub fn linked() -> bool {
    let h = helpers();
    h.linked.is_some() || h.raised.is_some()
}

/// Whether a helper with administrator rights is linked (then every look and act goes to it).
pub fn raised_linked() -> bool {
    helpers().raised.is_some()
}

/// The helper's answer to request `req`.
pub fn reply(req: u64, answer: Result<Value, String>) {
    if let Some(tx) = helpers().waiting.remove(&req) {
        let _ = tx.send(answer);
    }
}

/// Hands one look or act to the linked helper and waits for its answer.
pub fn ask(op: &str, args: &Value) -> Result<Value, String> {
    ask_within(op, args, ANSWER_TIME)
}

fn ask_within(op: &str, args: &Value, time: Duration) -> Result<Value, String> {
    let (tx, rx) = mpsc::channel();
    let (req, link) = {
        let mut h = helpers();
        let Some((link, sink)) = h.raised.clone().or_else(|| h.linked.clone()) else {
            return Err(NO_HELPER.into());
        };
        let req = h.next;
        h.next += 1;
        h.waiting.insert(req, tx);
        (req, (link, sink))
    };
    if link
        .1
        .send(json!({"req": req, "op": op, "args": args}))
        .is_err()
    {
        let mut h = helpers();
        h.waiting.remove(&req);
        // Gone: forgotten, unless a newer helper linked meanwhile.
        if h.linked.as_ref().is_some_and(|(id, _)| *id == link.0) {
            h.linked = None;
        }
        if h.raised.as_ref().is_some_and(|(id, _)| *id == link.0) {
            h.raised = None;
        }
        drop(h);
        // The other helper, if one is linked.
        return ask_within(op, args, time);
    }
    match rx.recv_timeout(time) {
        Ok(answer) => answer,
        Err(_) => {
            helpers().waiting.remove(&req);
            Err("The screen helper did not answer in time.".into())
        }
    }
}

/// The helper itself (`jagnar.exe --screen-helper --data <folder>`): links to the master of `dir` whenever it runs,
/// does what it is handed, and links again after the master restarts. One per data folder.
pub fn run(dir: &Path) {
    // In session 0 it could see nothing either; only one per data folder.
    #[cfg(all(windows, feature = "desktop"))]
    if crate::screen::session_zero() || !only_one(dir, raised_here()) {
        return;
    }
    // The administrator helper ends when it is turned off (its sign-in task removed): nobody but an administrator
    // could end it otherwise, and the master would go on handing it every look and act. Two misses in a row, so one
    // slow Task Scheduler answer does not end it.
    #[cfg(all(windows, feature = "desktop"))]
    if raised_here() {
        let dir = dir.to_path_buf();
        std::thread::spawn(move || {
            let mut missed = 0;
            loop {
                std::thread::sleep(Duration::from_secs(20));
                missed = if crate::master::service::admin_helper_task_set(&dir) {
                    0
                } else {
                    missed + 1
                };
                if missed >= 2 {
                    std::process::exit(0);
                }
            }
        });
    }
    loop {
        if let Some((stream, token)) = crate::master::service_link(dir) {
            serve(stream, &token);
        }
        std::thread::sleep(Duration::from_secs(5));
    }
}

/// One link to the master, until it ends.
fn serve(stream: std::net::TcpStream, token: &str) {
    let Ok(w) = stream.try_clone() else { return };
    let out = Arc::new(Mutex::new(w));
    let say = |out: &Arc<Mutex<std::net::TcpStream>>, v: &Value| {
        let mut w = out.lock().unwrap_or_else(|e| e.into_inner());
        writeln!(w, "{v}").and_then(|_| w.flush()).is_ok()
    };
    if !say(&out, &json!({"token": token, "from": "screen"}))
        || !say(
            &out,
            &json!({"id": "attach", "cmd": "screen_helper_attach", "args": {"onEvent": "screen", "raised": raised_here()}}),
        )
    {
        return;
    }
    for line in BufReader::new(stream).lines().map_while(Result::ok) {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if msg["id"] == "attach" && msg.get("err").is_some() {
            return; // an older master that does not know the helper
        }
        if msg["stream"] != "screen" {
            continue;
        }
        let event = msg["event"].clone();
        let out = out.clone();
        std::thread::spawn(move || {
            let req = event["req"].as_u64().unwrap_or(0);
            let args = match crate::screen::here(event["op"].as_str().unwrap_or(""), &event["args"])
            {
                Ok(v) => json!({"req": req, "ok": v}),
                Err(e) => json!({"req": req, "err": e}),
            };
            say(
                &out,
                &json!({"id": format!("r{req}"), "cmd": "screen_helper_reply", "args": args}),
            );
        });
    }
}

/// Whether this process runs with administrator rights.
fn raised_here() -> bool {
    #[cfg(all(windows, feature = "desktop"))]
    {
        crate::screen::raised_here()
    }
    #[cfg(not(all(windows, feature = "desktop")))]
    false
}

/// Whether this is the only helper of its kind for `dir` (a named mutex, kept for the process's life; one plain and
/// one with administrator rights may run side by side).
#[cfg(all(windows, feature = "desktop"))]
fn only_one(dir: &Path, raised: bool) -> bool {
    use sha2::Digest;
    use windows::Win32::Foundation::{ERROR_ALREADY_EXISTS, GetLastError};
    use windows::Win32::System::Threading::CreateMutexW;
    let hash = sha2::Sha256::digest(dir.to_string_lossy().to_lowercase().as_bytes());
    let name: String = format!(
        "Local\\JagnarScreenHelper-{}{}",
        hash.iter()
            .take(8)
            .map(|b| format!("{b:02x}"))
            .collect::<String>(),
        if raised { "-admin" } else { "" }
    );
    let wide: Vec<u16> = name.encode_utf16().chain([0]).collect();
    // SAFETY: a named mutex; its handle is kept open on purpose until the process ends.
    unsafe {
        match CreateMutexW(None, true, windows::core::PCWSTR(wide.as_ptr())) {
            Ok(_) => GetLastError() != ERROR_ALREADY_EXISTS,
            Err(_) => false,
        }
    }
}

/// Windows: the helper starts with the user's sign-in while start at boot is on (the current user's Run list), and
/// starts now when turned on (the user is signed in at that moment).
#[cfg(windows)]
pub fn at_sign_in(dir: &Path, on: bool) -> Result<(), String> {
    use windows_sys::Win32::System::Registry::{
        HKEY_CURRENT_USER, REG_SZ, RegDeleteKeyValueW, RegSetKeyValueW,
    };
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
    let key = wide(r"Software\Microsoft\Windows\CurrentVersion\Run");
    let name = wide(&run_name(dir));
    if !on {
        // SAFETY: deletes one value under the current user's Run key (absent is fine).
        unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, key.as_ptr(), name.as_ptr()) };
        return Ok(());
    }
    let app = app_exe()
        .ok_or("The Jagnar app is not next to this master, so the screen helper cannot start.")?;
    let line = run_line(&app, dir);
    let value = wide(&line);
    // SAFETY: writes one string value; the size is in bytes and counts the closing zero.
    let code = unsafe {
        RegSetKeyValueW(
            HKEY_CURRENT_USER,
            key.as_ptr(),
            name.as_ptr(),
            REG_SZ,
            value.as_ptr().cast(),
            (value.len() * 2) as u32,
        )
    };
    if code != 0 {
        return Err(format!(
            "The screen helper could not be set to start with your sign-in (error {code})."
        ));
    }
    // Now too, when this runs in the signed-in session (from session 0 it would land there too; the sign-in starts
    // it). A helper already running keeps itself to one.
    if crate::screen::session_zero() {
        return Ok(());
    }
    use std::os::windows::process::CommandExt;
    let _ = std::process::Command::new(&app)
        .args(["--screen-helper", "--data"])
        .arg(dir)
        .creation_flags(0x0000_0008 | 0x0800_0000) // DETACHED_PROCESS | CREATE_NO_WINDOW
        .spawn();
    Ok(())
}

/// The Run list's name for the helper of `dir` (one per data folder).
pub fn run_name(dir: &Path) -> String {
    use sha2::Digest;
    let hash = sha2::Sha256::digest(dir.to_string_lossy().to_lowercase().as_bytes());
    format!(
        "Jagnar screen helper {:02x}{:02x}{:02x}{:02x}",
        hash[0], hash[1], hash[2], hash[3]
    )
}

/// What the Run list starts.
pub fn run_line(app: &Path, dir: &Path) -> String {
    format!(
        "\"{}\" --screen-helper --data \"{}\"",
        app.display(),
        dir.display()
    )
}

/// The desktop app next to this master (installed together).
#[cfg(windows)]
pub fn app_exe() -> Option<std::path::PathBuf> {
    let me = crate::data_location::current_exe().ok()?;
    let app = me.parent()?.join("jagnar.exe");
    app.is_file().then_some(app)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One process holds one registry: these tests run one after another.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());

    fn clear() {
        let mut h = helpers();
        h.linked = None;
        h.raised = None;
        h.waiting.clear();
    }

    #[test]
    fn without_a_helper_the_look_says_how_to_get_one() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        assert!(!linked());
        assert_eq!(ask("see", &json!({})).unwrap_err(), NO_HELPER);
    }

    #[test]
    fn a_linked_helper_answers_what_it_is_handed() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        // A helper that answers at once on its own thread, as the real one does over its link.
        attach(
            Sink::new(|e: Value| {
                let req = e["req"].as_u64().unwrap();
                let op = e["op"].as_str().unwrap().to_string();
                let x = e["args"]["x"].clone();
                std::thread::spawn(move || {
                    if op == "act" {
                        reply(req, Ok(json!({"done": x})));
                    } else {
                        reply(req, Err("no".into()));
                    }
                });
                true
            }),
            false,
        );
        assert!(linked());
        assert_eq!(ask("act", &json!({"x": 5})).unwrap(), json!({"done": 5}));
        assert_eq!(ask("see", &json!({})).unwrap_err(), "no");
        clear();
    }

    #[test]
    fn a_gone_helper_is_forgotten_and_a_silent_one_times_out() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        attach(Sink::new(|_: Value| false), false);
        assert_eq!(ask("see", &json!({})).unwrap_err(), NO_HELPER);
        assert!(!linked());
        attach(Sink::new(|_: Value| true), false);
        let e = ask_within("see", &json!({}), Duration::from_millis(50)).unwrap_err();
        assert!(e.contains("did not answer"), "{e}");
        assert!(helpers().waiting.is_empty());
        clear();
    }

    #[test]
    fn the_helper_with_administrator_rights_goes_first_and_the_plain_one_steps_in() {
        let _one = ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner());
        clear();
        let answering = |who: &'static str| {
            Sink::new(move |e: Value| {
                let req = e["req"].as_u64().unwrap();
                std::thread::spawn(move || reply(req, Ok(json!(who))));
                true
            })
        };
        attach(answering("plain"), false);
        assert!(!raised_linked());
        assert_eq!(ask("act", &json!({})).unwrap(), json!("plain"));
        attach(answering("raised"), true);
        assert!(raised_linked());
        assert_eq!(ask("act", &json!({})).unwrap(), json!("raised"));
        // The raised one is gone (signed out of its task, say): the plain one answers.
        attach(Sink::new(|_: Value| false), true);
        assert_eq!(ask("act", &json!({})).unwrap(), json!("plain"));
        assert!(!raised_linked());
        clear();
    }

    #[test]
    fn the_sign_in_start_names_the_app_and_the_data_folder() {
        let line = run_line(
            Path::new(r"D:\jagnar\jagnar.exe"),
            Path::new(r"C:\Users\A B\data"),
        );
        assert_eq!(
            line,
            r#""D:\jagnar\jagnar.exe" --screen-helper --data "C:\Users\A B\data""#
        );
        assert_eq!(run_name(Path::new("C:/x")), run_name(Path::new("c:/X")));
        assert_ne!(run_name(Path::new("C:/x")), run_name(Path::new("C:/y")));
    }
}
