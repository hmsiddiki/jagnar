//! Desktop notifications of the Inbox (24u part 4, session B): which new items are told on the desktop, quiet
//! hours, and several items arriving together told as one. Only the decisions live here (the core has no window);
//! showing them and reading the click is the desktop app's part (desktop_notify.rs). Do Not Disturb stays the
//! system's choice, and the Inbox keeps every item whatever is shown.

use crate::inbox::InboxItem;
use serde::{Deserialize, Serialize};

/// The owner's choices (Settings > Notifications), sent by the window.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct NotifySettings {
    /// Show new Inbox items as desktop notifications.
    pub desktop: bool,
    /// "questions": questions only; "problems": questions and problems; "all": also news (a run finished).
    pub what: String,
    /// Items arriving within a few seconds of each other are told in one notification.
    pub bundle: bool,
    /// Quiet hours: nothing is shown between `quiet_from` and `quiet_to` (minutes after midnight, local time).
    pub quiet: bool,
    pub quiet_from: u16,
    pub quiet_to: u16,
    /// A chat waiting for the owner (a question or a permission) while another app is in front: "forward" brings
    /// Jagnar's window forward at that chat when the chat used the screen (its job is in that other app; the job's
    /// window comes back once answered), other chats bounce the Dock icon or flash the taskbar with a notification;
    /// "notify" only bounces and notifies; "off" does nothing (the Inbox still has it).
    pub chat_prompts: String,
}

impl Default for NotifySettings {
    fn default() -> Self {
        Self {
            desktop: true,
            what: "problems".into(),
            bundle: true,
            quiet: false,
            quiet_from: 22 * 60,
            quiet_to: 7 * 60,
            chat_prompts: "forward".into(),
        }
    }
}

/// What Jagnar does when a chat starts waiting for the owner (`NotifySettings::chat_prompts`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ChatAction {
    /// Jagnar's window comes forward at the chat.
    Forward,
    /// The Dock icon bounces (the taskbar flashes) and a notification tells it.
    Notify,
    Nothing,
}

/// The choice for a chat that starts waiting: nothing while a Jagnar window is in front (the owner sees it) or with
/// "off"; forward only for a chat that used the screen (it is what covered Jagnar), else a notice.
pub fn chat_action(mode: &str, jagnar_front: bool, used_screen: bool) -> ChatAction {
    if jagnar_front || mode == "off" {
        ChatAction::Nothing
    } else if mode == "notify" || !used_screen {
        ChatAction::Notify
    } else {
        ChatAction::Forward
    }
}

/// How long items are gathered before one notification tells them all.
pub const BUNDLE_MS: u64 = 3000;

/// The address a click opens: one item, or the Inbox itself.
pub fn link(id: Option<&str>) -> String {
    match id {
        Some(id) => format!("jagnar://inbox/{id}"),
        None => "jagnar://inbox".into(),
    }
}

/// What a `jagnar://` address asks for: `Some(Some(id))` one item, `Some(None)` the Inbox, `None` not ours.
pub fn parse_link(url: &str) -> Option<Option<String>> {
    let rest = url.trim().strip_prefix("jagnar://")?;
    let rest = rest.trim_end_matches('/');
    let path = rest.strip_prefix("inbox")?;
    if path.is_empty() {
        return Some(None);
    }
    let id = path.strip_prefix('/')?;
    let ok = !id.is_empty()
        && id.len() <= 64
        && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-');
    Some(ok.then(|| id.to_string()))
}

/// Whether this new item is told on the desktop at all.
pub fn wanted(s: &NotifySettings, item: &InboxItem) -> bool {
    if !s.desktop || item.status != "open" || item.read {
        return false;
    }
    match item.kind_of.as_str() {
        "answer" => true,
        "problem" => s.what != "questions",
        _ => s.what == "all",
    }
}

/// Whether quiet hours hold this item back now. A reminder (T2) is not held: the owner set its time on purpose.
pub fn held_quiet(s: &NotifySettings, item: &InboxItem, minute: u16) -> bool {
    item.kind != "reminder" && quiet_now(s, minute)
}

/// Whether `minute` (after local midnight) falls in the quiet hours; a span past midnight (22:00-07:00) works.
pub fn quiet_now(s: &NotifySettings, minute: u16) -> bool {
    if !s.quiet || s.quiet_from == s.quiet_to {
        return false;
    }
    let (from, to) = (s.quiet_from % 1440, s.quiet_to % 1440);
    if from < to {
        minute >= from && minute < to
    } else {
        minute >= from || minute < to
    }
}

fn xml_text(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
        .replace('\'', "&apos;")
}

/// One notification as a Windows toast. `protocol`: a click starts its jagnar:// link (an installed Jagnar: from the
/// banner, the notification centre or with Jagnar closed); otherwise the program that showed it reads the click while
/// the banner shows (a test build). "long" keeps the banner about 25 s.
pub fn toast_xml(one: &Shown, protocol: bool) -> String {
    let url = link(one.id.as_deref());
    let launch = if protocol {
        format!(r#" activationType="protocol" launch="{}""#, xml_text(&url))
    } else {
        format!(r#" launch="{}""#, xml_text(&url))
    };
    let text = if one.text.is_empty() {
        String::new()
    } else {
        format!("<text>{}</text>", xml_text(&one.text))
    };
    format!(
        r#"<toast duration="long"{launch}><visual><binding template="ToastGeneric"><text>{}</text>{text}</binding></visual></toast>"#,
        xml_text(&one.title)
    )
}

/// One notification as shown.
#[derive(Debug, Clone, PartialEq)]
pub struct Shown {
    pub title: String,
    pub text: String,
    /// The item a click opens; none opens the Inbox.
    pub id: Option<String>,
}

fn short(s: &str, max: usize) -> String {
    let s = s.trim();
    if s.chars().count() <= max {
        return s.to_string();
    }
    let cut: String = s.chars().take(max.saturating_sub(1)).collect();
    format!("{}…", cut.trim_end())
}

/// "basevm378: " before a master's item (24z3 C2), nothing before This PC's own.
fn from(item: &InboxItem) -> String {
    item.machine
        .as_deref()
        .map(str::trim)
        .filter(|m| !m.is_empty())
        .map(|m| format!("{m}: "))
        .unwrap_or_default()
}

/// Y6 (y9-5): a plan's review list: answered like a question, but nothing waits on it.
fn is_review(item: &InboxItem) -> bool {
    item.source
        .as_ref()
        .and_then(|s| s.get("kind"))
        .and_then(|k| k.as_str())
        == Some("review")
}

fn one(item: &InboxItem) -> Shown {
    let what = match item.kind_of.as_str() {
        "answer" if is_review(item) => format!("To look at (nothing waits): {}", item.title),
        "answer" if item.kind == "reminder" => format!("Reminder: {}", item.title),
        "answer" => format!("Needs your answer: {}", item.title),
        "problem" => format!("Problem: {}", item.title),
        _ => item.title.clone(),
    };
    let title = format!("{}{what}", from(item));
    Shown {
        title: short(&title, 120),
        text: short(&item.text, 240),
        id: Some(item.id.clone()),
    }
}

/// The notifications for items gathered together: one each, or (bundled) one telling them all.
pub fn compose(items: &[InboxItem], bundle: bool) -> Vec<Shown> {
    if items.len() <= 1 || !bundle {
        return items.iter().map(one).collect();
    }
    let questions = items
        .iter()
        .filter(|i| i.kind_of == "answer" && !is_review(i))
        .count();
    let title = if questions > 0 {
        format!(
            "{} new in the Inbox ({questions} need{} your answer)",
            items.len(),
            if questions == 1 { "s" } else { "" }
        )
    } else {
        format!("{} new in the Inbox", items.len())
    };
    let mut lines: Vec<String> = items
        .iter()
        .take(3)
        .map(|i| short(&format!("{}{}", from(i), i.title), 70))
        .collect();
    if items.len() > 3 {
        lines.push(format!("and {} more", items.len() - 3));
    }
    vec![Shown {
        title,
        text: lines.join("\n"),
        id: None,
    }]
}

/// Minutes after local midnight, from the system's clock and time zone.
pub fn local_minute() -> u16 {
    #[cfg(windows)]
    {
        // SAFETY: GetLocalTime only fills the struct it is given.
        let mut t: windows_sys::Win32::Foundation::SYSTEMTIME = unsafe { std::mem::zeroed() };
        unsafe { windows_sys::Win32::System::SystemInformation::GetLocalTime(&mut t) };
        t.wHour * 60 + t.wMinute
    }
    #[cfg(unix)]
    {
        // SAFETY: localtime_r writes only into `tm`; a null result leaves it zeroed (midnight).
        unsafe {
            let now = libc::time(std::ptr::null_mut());
            let mut tm: libc::tm = std::mem::zeroed();
            libc::localtime_r(&now, &mut tm);
            (tm.tm_hour * 60 + tm.tm_min) as u16
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// T2: a reminder reads as one and shows in quiet hours; other items keep to them.
    #[test]
    fn reminders_read_as_reminders_and_pass_quiet_hours() {
        let mut item = crate::inbox::InboxItem {
            id: "r1".into(),
            at: 0,
            kind_of: "answer".into(),
            kind: "reminder".into(),
            title: "call the bank".into(),
            text: String::new(),
            read: false,
            key: None,
            open: None,
            form: None,
            source: None,
            status: "open".into(),
            answer: None,
            answered_by: None,
            answered_at: None,
            machine: None,
        };
        let s = NotifySettings {
            quiet: true,
            ..Default::default()
        };
        assert_eq!(one(&item).title, "Reminder: call the bank");
        assert!(!held_quiet(&s, &item, 23 * 60));
        item.kind = "run".into();
        assert!(held_quiet(&s, &item, 23 * 60));
    }

    /// y9-5: the plan's review list never says it needs an answer (nothing waits on it).
    #[test]
    fn a_review_list_says_to_look_at_not_needs_your_answer() {
        let mut list = item("answer", "2 things to look at from PLAN.md");
        list.source = Some(serde_json::json!({"kind": "review"}));
        let shown = compose(std::slice::from_ref(&list), false);
        assert_eq!(
            shown[0].title,
            "To look at (nothing waits): 2 things to look at from PLAN.md"
        );
        let both = compose(&[list, item("answer", "1a waits")], true);
        assert_eq!(both[0].title, "2 new in the Inbox (1 needs your answer)");
    }

    fn item(kind_of: &str, title: &str) -> InboxItem {
        InboxItem {
            id: format!("id-{title}"),
            at: 1,
            kind_of: kind_of.into(),
            kind: "run".into(),
            title: title.into(),
            text: "text".into(),
            read: false,
            key: None,
            open: None,
            form: None,
            source: None,
            status: "open".into(),
            answer: None,
            answered_by: None,
            answered_at: None,
            machine: None,
        }
    }

    #[test]
    fn links_round_trip_and_strangers_are_refused() {
        let id = "0b8e3c1a-1f2d-4c5e-9a7b-123456789abc";
        assert_eq!(parse_link(&link(Some(id))), Some(Some(id.to_string())));
        assert_eq!(parse_link(&link(None)), Some(None));
        assert_eq!(parse_link("jagnar://inbox/"), Some(None));
        assert_eq!(parse_link("jagnar://inbox/a b"), Some(None));
        assert_eq!(parse_link("jagnar://inbox/../x"), Some(None));
        assert_eq!(parse_link("jagnar://inboxes"), None);
        assert_eq!(parse_link("jagnar://other/1"), None);
        assert_eq!(parse_link("https://inbox/1"), None);
    }

    #[test]
    fn which_items_are_told() {
        let mut s = NotifySettings::default();
        assert!(wanted(&s, &item("answer", "q")));
        assert!(wanted(&s, &item("problem", "p")));
        assert!(!wanted(&s, &item("info", "i")));
        s.what = "questions".into();
        assert!(!wanted(&s, &item("problem", "p")));
        s.what = "all".into();
        assert!(wanted(&s, &item("info", "i")));
        let mut read = item("answer", "q");
        read.read = true;
        assert!(!wanted(&s, &read));
        s.desktop = false;
        assert!(!wanted(&s, &item("answer", "q")));
    }

    #[test]
    fn a_waiting_chat_comes_forward_only_when_it_used_the_screen_and_another_app_is_in_front() {
        assert_eq!(NotifySettings::default().chat_prompts, "forward");
        assert_eq!(chat_action("forward", false, true), ChatAction::Forward);
        assert_eq!(chat_action("forward", false, false), ChatAction::Notify);
        assert_eq!(chat_action("forward", true, true), ChatAction::Nothing);
        assert_eq!(chat_action("notify", false, true), ChatAction::Notify);
        assert_eq!(chat_action("notify", true, false), ChatAction::Nothing);
        assert_eq!(chat_action("off", false, true), ChatAction::Nothing);
        // An older window sends no choice: the default.
        let s: NotifySettings = serde_json::from_str(r#"{"desktop":true}"#).unwrap();
        assert_eq!(s.chat_prompts, "forward");
    }

    #[test]
    fn quiet_hours_across_midnight_and_within_a_day() {
        let mut s = NotifySettings {
            quiet: true,
            ..Default::default()
        };
        assert!(quiet_now(&s, 23 * 60));
        assert!(quiet_now(&s, 3 * 60));
        assert!(!quiet_now(&s, 7 * 60));
        assert!(!quiet_now(&s, 12 * 60));
        s.quiet_from = 12 * 60;
        s.quiet_to = 13 * 60;
        assert!(quiet_now(&s, 12 * 60 + 30));
        assert!(!quiet_now(&s, 13 * 60));
        s.quiet = false;
        assert!(!quiet_now(&s, 12 * 60 + 30));
    }

    #[test]
    fn items_together_are_told_once_when_bundled() {
        let items = vec![
            item("answer", "1a waits"),
            item("problem", "Sign-in"),
            item("info", "Run finished"),
            item("info", "More"),
        ];
        let one_each = compose(&items, false);
        assert_eq!(one_each.len(), 4);
        assert_eq!(one_each[0].title, "Needs your answer: 1a waits");
        assert_eq!(one_each[0].id.as_deref(), Some("id-1a waits"));
        let bundled = compose(&items, true);
        assert_eq!(bundled.len(), 1);
        assert_eq!(bundled[0].title, "4 new in the Inbox (1 needs your answer)");
        assert_eq!(
            bundled[0].text,
            "1a waits\nSign-in\nRun finished\nand 1 more"
        );
        assert_eq!(bundled[0].id, None);
        assert_eq!(
            compose(&items[..1], true)[0].id.as_deref(),
            Some("id-1a waits")
        );
    }

    #[test]
    fn a_masters_item_names_its_machine() {
        let on_vps = |kind_of: &str, title: &str| InboxItem {
            machine: Some("basevm378".into()),
            ..item(kind_of, title)
        };
        let shown = compose(&[on_vps("answer", "1a waits")], false);
        assert_eq!(shown[0].title, "basevm378: Needs your answer: 1a waits");
        let blank = InboxItem {
            machine: Some("  ".into()),
            ..item("info", "Run finished")
        };
        assert_eq!(compose(&[blank], false)[0].title, "Run finished");
        let bundled = compose(
            &[on_vps("info", "Run finished"), item("info", "Here")],
            true,
        );
        assert_eq!(bundled[0].text, "basevm378: Run finished\nHere");
    }
}
