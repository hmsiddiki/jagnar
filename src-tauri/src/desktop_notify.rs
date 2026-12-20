//! Desktop notifications, the window part (24u part 4, session B): shows what notify.rs decided and brings Jagnar to
//! the front with the Inbox open when one is clicked.
//!
//! Windows: an installed Jagnar sends toasts under its own app id (the Start-menu shortcut's) with a protocol launch
//! "jagnar://inbox/<id>", so a click on the banner, on the copy in the notification centre or with Jagnar closed all
//! come in as that link (a running Jagnar gets it from the single-instance plugin). A test build has no shortcut: it
//! sends under PowerShell's app id and reads the click in the process, which works while the banner shows.
//! Linux and macOS: notify-rust, a thread waits for the click. A banner timing out is not an answer; the Inbox keeps
//! every item.

use crate::inbox::InboxItem;
use crate::notify::{self, NotifySettings, Shown};
use std::sync::Mutex;
use tauri::{AppHandle, Emitter, Manager};

/// The event a window gets to open its Inbox (at one item, or at the top).
pub const OPEN_EVENT: &str = "jagnar-inbox-open";

#[derive(Default)]
pub struct Notifier {
    settings: Mutex<NotifySettings>,
    /// Items gathered for one notification, and whether the gathering has started.
    gathered: Mutex<(Vec<InboxItem>, bool)>,
    /// A click that started Jagnar: kept until the window is ready to ask for it.
    at_start: Mutex<Option<Option<String>>>,
    /// A master's items already told (each window following that master asks), so each shows once.
    told: Mutex<std::collections::VecDeque<String>>,
    /// Shown toasts, kept so their click handlers live as long as the banner (test builds).
    #[cfg(windows)]
    toasts: Mutex<std::collections::VecDeque<windows::UI::Notifications::ToastNotification>>,
    /// wn1: shown notices and the Inbox items each tells, withdrawn once those are all answered or gone.
    kept: Mutex<std::collections::VecDeque<Kept>>,
}

/// wn1: a shown notice: the Inbox items it tells, and how to take it away again.
struct Kept {
    items: Vec<String>,
    handle: Handle,
}

enum Handle {
    /// The toast and the app id it was sent under.
    #[cfg(windows)]
    Toast(windows::UI::Notifications::ToastNotification, String),
    /// The notification's id at the desktop's notification server.
    #[cfg(target_os = "linux")]
    Xdg(u32),
    /// Nothing to take away with (macOS: notify-rust cannot close a notice there; tests).
    #[allow(dead_code)]
    Gone,
}

/// The notices whose items are all in `gone` (each notice forgets the items in it); the rest stay kept.
fn settle(kept: &mut std::collections::VecDeque<Kept>, gone: &[String]) -> Vec<Kept> {
    for k in kept.iter_mut() {
        k.items.retain(|i| !gone.contains(i));
    }
    let (done, keep): (Vec<Kept>, Vec<Kept>) = kept.drain(..).partition(|k| k.items.is_empty());
    kept.extend(keep);
    done
}

/// wn1: these Inbox items were answered or went away (answered on another device, say): their notices are taken
/// off the desktop, so a banner GNOME held while nobody used the computer does not ask for an answer already given.
pub fn withdraw(app: &AppHandle, gone: &[String]) {
    let Some(n) = app.try_state::<Notifier>() else {
        return;
    };
    let done = settle(&mut n.kept.lock().unwrap(), gone);
    for k in done {
        close(k.handle);
    }
}

fn close(handle: Handle) {
    match handle {
        #[cfg(windows)]
        Handle::Toast(toast, app_id) => {
            use windows::UI::Notifications::ToastNotificationManager;
            use windows::core::HSTRING;
            let _ = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))
                .and_then(|n| n.Hide(&toast));
        }
        // The handle that could close it waits for the click: a notice with the same id replaces it and is closed.
        #[cfg(target_os = "linux")]
        Handle::Xdg(id) => {
            if let Ok(h) = notify_rust::Notification::new()
                .id(id)
                .appname("Jagnar")
                .summary("Answered")
                .show()
            {
                h.close();
            }
        }
        Handle::Gone => {}
    }
}

#[cfg(any(windows, target_os = "linux"))]
fn keep(app: &AppHandle, items: &[String], handle: Handle) {
    if items.is_empty() {
        return;
    }
    if let Some(n) = app.try_state::<Notifier>() {
        let mut kept = n.kept.lock().unwrap();
        kept.push_back(Kept {
            items: items.to_vec(),
            handle,
        });
        while kept.len() > 50 {
            kept.pop_front();
        }
    }
}

impl Notifier {
    pub fn set(&self, s: NotifySettings) {
        *self.settings.lock().unwrap() = s;
    }

    /// True the first time this item is seen (a short list of the last ids is kept).
    pub fn first_time(&self, id: &str) -> bool {
        let mut told = self.told.lock().unwrap();
        if told.iter().any(|t| t == id) {
            return false;
        }
        if told.len() >= 200 {
            told.pop_front();
        }
        told.push_back(id.to_string());
        true
    }

    /// The click that started Jagnar, once.
    pub fn take_start(&self) -> Option<Option<String>> {
        self.at_start.lock().unwrap().take()
    }
}

/// An installed Jagnar (not a test build out of `target/`): its own app id and the jagnar:// link work. Only Windows
/// asks (macOS: m4 shows every Jagnar.app build as Jagnar); unused elsewhere, and clippy fails CI on that.
#[cfg(windows)]
fn installed() -> bool {
    !crate::data_location::from_source()
}

/// A new Inbox item of This PC: told on the desktop when This PC's settings want it.
pub fn new_item(app: &AppHandle, item: &InboxItem) {
    new_item_by(app, item, None);
}

/// A new Inbox item: told when its machine's settings want it (24z3 D2: a master's item by that master's
/// Notifications settings, which the window sends with it; This PC's otherwise).
pub fn new_item_by(app: &AppHandle, item: &InboxItem, machine: Option<NotifySettings>) {
    let Some(n) = app.try_state::<Notifier>() else {
        return;
    };
    let s = machine.unwrap_or_else(|| n.settings.lock().unwrap().clone());
    if !notify::wanted(&s, item) || notify::held_quiet(&s, item, notify::local_minute()) {
        return;
    }
    if !s.bundle {
        for one in notify::compose(std::slice::from_ref(item), false) {
            show(app, &one, &[]);
        }
        return;
    }
    let mut g = n.gathered.lock().unwrap();
    g.0.push(item.clone());
    if g.1 {
        return;
    }
    g.1 = true;
    let app = app.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(notify::BUNDLE_MS));
        let Some(n) = app.try_state::<Notifier>() else {
            return;
        };
        let items = {
            let mut g = n.gathered.lock().unwrap();
            g.1 = false;
            std::mem::take(&mut g.0)
        };
        let ids: Vec<String> = items.iter().map(|i| i.id.clone()).collect();
        for one in notify::compose(&items, true) {
            show(&app, &one, &ids);
        }
    });
}

/// A test notification from Settings (quiet hours do not apply to it).
pub fn test(app: &AppHandle) -> Result<(), String> {
    let one = Shown {
        title: "Jagnar notifications are on".into(),
        text: "Questions from your plan runs show here. Click to open the Inbox.".into(),
        id: None,
    };
    show_now(app, &one, &[])
}

/// A notice of the window's own (M5a: the last window closed while work goes on), shown even in quiet hours: the
/// owner just did something and this is the answer to it. A click opens the Inbox.
pub fn notice(app: &AppHandle, title: &str, text: &str) -> Result<(), String> {
    let one = Shown {
        title: title.into(),
        text: text.into(),
        id: None,
    };
    show_now(app, &one, &[])
}

/// Shows a notice; `bundled` are the items a notice for several tells (one item's notice names its own).
fn show(app: &AppHandle, one: &Shown, bundled: &[String]) {
    let items: Vec<String> = one
        .id
        .clone()
        .map(|i| vec![i])
        .unwrap_or_else(|| bundled.to_vec());
    if let Err(e) = show_now(app, one, &items) {
        eprintln!("Desktop notification failed: {e}");
    }
}

/// The window each chat's job was in when Jagnar came forward for it, by chat: put in front again once answered.
static GIVE_BACK: std::sync::LazyLock<Mutex<std::collections::HashMap<String, u64>>> =
    std::sync::LazyLock::new(Mutex::default);

/// A chat started or stopped waiting for the owner (a question card or a permission). Waiting, with another app in
/// front: Jagnar's window comes forward (a chat that used the screen; the window its job was in is kept) or the Dock
/// icon bounces / the taskbar flashes with a notification, by `NotifySettings::chat_prompts`. Answered, with Jagnar
/// still in front: the kept window goes in front again, so the job goes on where it was. Answers what was done.
pub fn chat_front(
    app: &AppHandle,
    session: &str,
    waiting: bool,
    screen: bool,
    title: &str,
) -> &'static str {
    let Some(n) = app.try_state::<Notifier>() else {
        return "nothing";
    };
    let s = n.settings.lock().unwrap().clone();
    let ours_front = app
        .webview_windows()
        .values()
        .any(|w| w.is_focused().unwrap_or(false));
    let mut back = GIVE_BACK.lock().unwrap_or_else(|e| e.into_inner());
    if !waiting {
        let Some(id) = back.remove(session) else {
            return "nothing";
        };
        drop(back);
        if !ours_front {
            // The owner went elsewhere meanwhile: left where they are.
            return "nothing";
        }
        let act = serde_json::json!({"act": "window", "id": id, "do": "focus"});
        return match crate::screen::run("act", &act) {
            Ok(_) => "given back",
            Err(e) => {
                eprintln!("The job's window could not be put in front again: {e}");
                "nothing"
            }
        };
    }
    match notify::chat_action(&s.chat_prompts, ours_front, screen) {
        notify::ChatAction::Forward => {
            // A second question of the same chat keeps the window of the first.
            if !back.contains_key(session)
                && let Some(id) = front_window()
            {
                back.insert(session.to_string(), id);
            }
            drop(back);
            crate::desktop::bring_forward(app);
            "forward"
        }
        notify::ChatAction::Notify => {
            drop(back);
            let windows = app.webview_windows();
            if let Some(w) = windows.get("main").or_else(|| windows.values().next()) {
                let _ = w.request_user_attention(Some(tauri::UserAttentionType::Critical));
            }
            if s.desktop && !notify::quiet_now(&s, notify::local_minute()) {
                let name = if title.trim().is_empty() {
                    "A chat"
                } else {
                    title.trim()
                };
                let one = Shown {
                    title: format!("{name} is waiting for you"),
                    text: "It asks a question or for your permission in Jagnar.".into(),
                    id: None,
                };
                show(app, &one, &[]);
            }
            "notify"
        }
        notify::ChatAction::Nothing => {
            // Answered here in Jagnar: nothing to give back later.
            back.remove(session);
            "nothing"
        }
    }
}

/// The window in front now, when it is not Jagnar's own (a look without pictures or parts: only the window list).
fn front_window() -> Option<u64> {
    let look = crate::screen::Look {
        max_side: 0,
        windows_deep: 0,
        max_elements: 0,
    };
    let seen = crate::screen::see(&look).ok()?;
    let me = std::process::id();
    seen.windows
        .iter()
        .find(|w| w.focused)
        .filter(|w| w.pid != me)
        .map(|w| w.id)
}

/// Brings a Jagnar window to the front and opens its Inbox (at the item, when there is one).
pub fn open(app: &AppHandle, id: Option<String>) {
    let windows = app.webview_windows();
    let win = windows.get("main").or_else(|| windows.values().next());
    let Some(win) = win else { return };
    let _ = win.unminimize();
    let _ = win.show();
    let _ = win.set_focus();
    let _ = app.emit_to(win.label(), OPEN_EVENT, serde_json::json!({ "id": id }));
}

/// The links among a start's arguments (a click on a notification starts Jagnar with "jagnar://inbox/<id>").
fn links(args: &[String]) -> Option<Option<String>> {
    args.iter().find_map(|a| notify::parse_link(a))
}

/// Jagnar was started with a link: kept for the window, which asks once it is ready.
pub fn started_with(app: &AppHandle, args: &[String]) {
    if let (Some(n), Some(target)) = (app.try_state::<Notifier>(), links(args)) {
        *n.at_start.lock().unwrap() = Some(target);
    }
}

/// Jagnar was started again while running (single instance): a link opens the Inbox, anything else just brings the
/// window to the front.
pub fn second_start(app: &AppHandle, args: &[String]) {
    match links(args) {
        Some(target) => open(app, target),
        None => {
            let windows = app.webview_windows();
            if let Some(win) = windows.get("main").or_else(|| windows.values().next()) {
                let _ = win.unminimize();
                let _ = win.show();
                let _ = win.set_focus();
            }
        }
    }
}

/// A link that reached Jagnar another way (macOS hands links to the running app).
#[cfg(target_os = "macos")]
pub fn opened_url(app: &AppHandle, url: &str) {
    if let Some(target) = notify::parse_link(url) {
        open(app, target);
    }
}

/// PowerShell's app id: Windows shows toasts sent under it from a program that has no Start-menu shortcut.
#[cfg(windows)]
pub(crate) const POWERSHELL_APP_ID: &str =
    "{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\\WindowsPowerShell\\v1.0\\powershell.exe";

#[cfg(windows)]
fn show_now(app: &AppHandle, one: &Shown, items: &[String]) -> Result<(), String> {
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::core::HSTRING;

    let own = installed();
    let xml = notify::toast_xml(one, own);
    let err = |e: windows::core::Error| e.message().to_string();
    let doc = XmlDocument::new().map_err(err)?;
    doc.LoadXml(&HSTRING::from(xml)).map_err(err)?;
    let toast = ToastNotification::CreateToastNotification(&doc).map_err(err)?;
    if !own {
        let app = app.clone();
        let id = one.id.clone();
        toast
            .Activated(&TypedEventHandler::new(move |_, _| {
                open(&app, id.clone());
                Ok(())
            }))
            .map_err(err)?;
    }
    let app_id = if own {
        app.config().identifier.as_str()
    } else {
        POWERSHELL_APP_ID
    };
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))
        .and_then(|n| n.Show(&toast))
        .map_err(err)?;
    keep(app, items, Handle::Toast(toast.clone(), app_id.to_string()));
    if let Some(n) = app.try_state::<Notifier>() {
        let mut kept = n.toasts.lock().unwrap();
        kept.push_back(toast);
        while kept.len() > 20 {
            kept.pop_front();
        }
    }
    Ok(())
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
fn show_now(app: &AppHandle, one: &Shown, items: &[String]) -> Result<(), String> {
    // m4: shown as Jagnar (its bundle id) whenever it runs from Jagnar.app, a test build included.
    #[cfg(target_os = "macos")]
    crate::master_notify::mac_set_sender(&app.config().identifier);
    let mut n = notify_rust::Notification::new();
    n.summary(&one.title).body(&one.text).appname("Jagnar");
    // Linux: "default" is the click on the notification itself (no button is shown for it).
    #[cfg(target_os = "linux")]
    n.action("default", "Open");
    let handle = n.show().map_err(|e| e.to_string())?;
    #[cfg(target_os = "linux")]
    keep(app, items, Handle::Xdg(handle.id()));
    #[cfg(target_os = "macos")]
    let _ = items;
    let app = app.clone();
    let id = one.id.clone();
    // Waits until the notification is clicked or closed (macOS sends it here); never on the caller's thread.
    std::thread::spawn(move || {
        handle.wait_for_action(|action| {
            if action == "default" {
                open(&app, id);
            }
        });
    });
    Ok(())
}

/// O4: the voice's sign while it listens ("Listening…"), silent and short; no text takes it away. One at a time.
#[cfg(windows)]
pub fn voice_notice(app: &AppHandle, text: Option<&str>) -> Result<(), String> {
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};
    use windows::core::HSTRING;

    let own = installed();
    let app_id = if own {
        app.config().identifier.as_str()
    } else {
        POWERSHELL_APP_ID
    };
    let err = |e: windows::core::Error| e.message().to_string();
    if let Ok(h) = ToastNotificationManager::History() {
        let _ = h.RemoveGroupedTagWithId(
            &HSTRING::from("voice"),
            &HSTRING::from("jagnar"),
            &HSTRING::from(app_id),
        );
    }
    let Some(text) = text else { return Ok(()) };
    let one = Shown {
        title: "Jagnar".into(),
        text: text.into(),
        id: None,
    };
    let xml = notify::toast_xml(&one, own)
        .replacen(r#"<toast duration="long""#, r#"<toast duration="short""#, 1)
        .replacen("</toast>", r#"<audio silent="true"/></toast>"#, 1);
    let doc = XmlDocument::new().map_err(err)?;
    doc.LoadXml(&HSTRING::from(xml)).map_err(err)?;
    let toast = ToastNotification::CreateToastNotification(&doc).map_err(err)?;
    toast.SetTag(&HSTRING::from("voice")).map_err(err)?;
    toast.SetGroup(&HSTRING::from("jagnar")).map_err(err)?;
    ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(app_id))
        .and_then(|n| n.Show(&toast))
        .map_err(err)
}

#[cfg(any(target_os = "linux", target_os = "macos"))]
pub fn voice_notice(_app: &AppHandle, text: Option<&str>) -> Result<(), String> {
    let Some(text) = text else { return Ok(()) };
    // Without the sender set first, the voice's first notice asked "Where is use_default?" instead of showing (Mac).
    #[cfg(target_os = "macos")]
    crate::master_notify::mac_set_sender(&_app.config().identifier);
    let mut n = notify_rust::Notification::new();
    n.summary("Jagnar")
        .body(text)
        .appname("Jagnar")
        .timeout(4000);
    #[cfg(target_os = "linux")]
    n.hint(notify_rust::Hint::SuppressSound(true));
    n.show().map(|_| ()).map_err(|e| e.to_string())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
pub fn voice_notice(_app: &AppHandle, _text: Option<&str>) -> Result<(), String> {
    Ok(())
}

#[cfg(not(any(windows, target_os = "linux", target_os = "macos")))]
fn show_now(_app: &AppHandle, _one: &Shown, _items: &[String]) -> Result<(), String> {
    Err("Desktop notifications are not available on this system.".into())
}

#[cfg(test)]
mod wn1_tests {
    use super::*;

    fn kept(items: &[&str]) -> Kept {
        Kept {
            items: items.iter().map(|s| s.to_string()).collect(),
            handle: Handle::Gone,
        }
    }

    /// wn1: a notice goes once every item it tells is answered or gone; a notice for several waits for all of them.
    #[test]
    fn a_notice_is_withdrawn_when_all_its_items_are_gone() {
        let mut k: std::collections::VecDeque<Kept> =
            [kept(&["a"]), kept(&["b", "c"]), kept(&["d"])].into();
        let done = settle(&mut k, &["a".into(), "b".into()]);
        assert_eq!(done.len(), 1, "a's notice");
        assert_eq!(k.len(), 2, "b+c waits for c, d stays");
        let done = settle(&mut k, &["c".into()]);
        assert_eq!(done.len(), 1);
        assert_eq!(
            k.iter().map(|x| x.items.clone()).collect::<Vec<_>>(),
            vec![vec!["d".to_string()]]
        );
    }
}
