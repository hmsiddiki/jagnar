//! The spelling fixes in Jagnar's own right-click menu (owner, 2026-12-02: the browser's menu does not match the app).
//! A page cannot read the spell checker's suggestions, but WebView2 hands its menu to the app before showing it: on a
//! right-click in an editable field the browser's menu is held back (Handled), its items go to the window as
//! "jagnar-spelling", and the window shows them in Jagnar's menu. The owner's pick goes back as the menu's selected
//! command, so WebView2 replaces the word itself (undo works as for typing). Windows only; elsewhere the window keeps
//! its own menu without fixes.

use serde::Serialize;

/// One item of the browser's menu, as the window sees it.
#[derive(Clone, Debug, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Item {
    pub name: String,
    pub label: String,
    pub command_id: i32,
    /// "command", "separator", "submenu", "checkbox" or "radio".
    pub kind: String,
    pub enabled: bool,
}

/// The menu handed to the window (built only where WebView2 hands it over: Windows).
#[cfg_attr(not(windows), allow(dead_code))]
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Asked {
    pub id: u64,
    pub items: Vec<Item>,
}

/// A menu label without its keyboard-access marks ("&Paste" becomes "Paste", "&&" stays one "&").
#[cfg_attr(not(windows), allow(dead_code))]
pub fn plain_label(label: &str) -> String {
    let mut out = String::new();
    let mut it = label.chars().peekable();
    while let Some(c) = it.next() {
        if c == '&' {
            if it.peek() == Some(&'&') {
                out.push('&');
                it.next();
            }
            continue;
        }
        out.push(c);
    }
    out
}

/// Gives the spelling items without words the suggestions in order; items left without one are dropped (a fix with no
/// word cannot be shown).
#[cfg_attr(not(windows), allow(dead_code))]
pub fn fill_labels(items: &mut Vec<Item>, words: &[String]) {
    let mut next = words.iter();
    items.retain_mut(|i| {
        if i.name != "spellcheck" || !i.label.is_empty() {
            return true;
        }
        match next.next() {
            Some(w) if !w.is_empty() => {
                i.label = w.clone();
                true
            }
            _ => false,
        }
    });
}

#[cfg(windows)]
mod win {
    use super::{Asked, Item, plain_label};
    use std::cell::RefCell;
    use std::collections::HashMap;
    use tauri::{Emitter, Manager};
    use webview2_com::ContextMenuRequestedEventHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::*;
    use windows::core::{BOOL, Interface, PWSTR};

    thread_local! {
        /// Menus waiting for the owner's pick (only touched on the window's own thread).
        static PENDING: RefCell<HashMap<u64, (ICoreWebView2ContextMenuRequestedEventArgs, ICoreWebView2Deferral)>> =
            RefCell::new(HashMap::new());
        static NEXT: RefCell<u64> = const { RefCell::new(1) };
    }

    fn text(get: impl FnOnce(*mut PWSTR) -> windows::core::Result<()>) -> String {
        let mut p = PWSTR::null();
        if get(&mut p).is_err() {
            return String::new();
        }
        webview2_com::take_pwstr(p)
    }

    unsafe fn items(
        args: &ICoreWebView2ContextMenuRequestedEventArgs,
    ) -> windows::core::Result<Vec<Item>> {
        let list = unsafe { args.MenuItems()? };
        let mut n = 0u32;
        unsafe { list.Count(&mut n)? };
        let mut out = Vec::new();
        for i in 0..n {
            let item = unsafe { list.GetValueAtIndex(i)? };
            let mut id = 0i32;
            let mut kind = COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND::default();
            let mut enabled = BOOL(0);
            unsafe {
                item.CommandId(&mut id)?;
                item.Kind(&mut kind)?;
                item.IsEnabled(&mut enabled)?;
            }
            let kind = match kind {
                COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SEPARATOR => "separator",
                COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_SUBMENU => "submenu",
                COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_CHECK_BOX => "checkbox",
                COREWEBVIEW2_CONTEXT_MENU_ITEM_KIND_RADIO => "radio",
                _ => "command",
            };
            out.push(Item {
                name: text(|p| unsafe { item.Name(p) }),
                label: plain_label(&text(|p| unsafe { item.Label(p) })),
                command_id: id,
                kind: kind.into(),
                enabled: enabled.as_bool(),
            });
        }
        Ok(out)
    }

    /// The Windows spell checker's suggestions for `word`, in the owner's language (English when that one has none).
    fn suggestions(word: &str) -> Vec<String> {
        use windows::Win32::Globalization::{
            GetUserDefaultLocaleName, ISpellCheckerFactory, SpellCheckerFactory,
        };
        use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, CoTaskMemFree};
        use windows::core::HSTRING;
        if word.is_empty() {
            return vec![];
        }
        let mut buf = [0u16; 85];
        let n = unsafe { GetUserDefaultLocaleName(&mut buf) };
        let mine = String::from_utf16_lossy(&buf[..(n.max(1) as usize - 1)]);
        let Ok(factory) = (unsafe {
            CoCreateInstance::<_, ISpellCheckerFactory>(
                &SpellCheckerFactory,
                None,
                CLSCTX_INPROC_SERVER,
            )
        }) else {
            return vec![];
        };
        for tag in [mine.as_str(), "en-US"] {
            let tag = HSTRING::from(tag);
            if !unsafe { factory.IsSupported(&tag) }.is_ok_and(|b| b.as_bool()) {
                continue;
            }
            let Ok(checker) = (unsafe { factory.CreateSpellChecker(&tag) }) else {
                continue;
            };
            let Ok(list) = (unsafe { checker.Suggest(&HSTRING::from(word)) }) else {
                continue;
            };
            let mut out = Vec::new();
            loop {
                let mut one = [PWSTR::null()];
                let mut got = 0u32;
                let hr = unsafe { list.Next(&mut one, Some(&mut got)) };
                if hr.is_err() || got == 0 {
                    break;
                }
                out.push(unsafe { one[0].to_string() }.unwrap_or_default());
                unsafe { CoTaskMemFree(Some(one[0].0 as *const _)) };
            }
            return out;
        }
        vec![]
    }

    /// Takes over the browser's menu in editable fields of `window`.
    pub fn install(window: &tauri::WebviewWindow) {
        let app = window.app_handle().clone();
        let _ = window.with_webview(move |wv| {
            let Ok(core) = (unsafe { wv.controller().CoreWebView2() }) else {
                return;
            };
            // ContextMenuRequested needs WebView2 runtime 1.0.1185 or later; older ones keep the browser's menu.
            let Ok(core11) = core.cast::<ICoreWebView2_11>() else {
                return;
            };
            let handler = ContextMenuRequestedEventHandler::create(Box::new(move |_, args| {
                let Some(args) = args else { return Ok(()) };
                let target = unsafe { args.ContextMenuTarget()? };
                let mut editable = BOOL(0);
                unsafe { target.IsEditable(&mut editable)? };
                if !editable.as_bool() {
                    return Ok(());
                }
                let mut items = unsafe { items(&args)? };
                // WebView2 hands the spelling fixes over as commands without their words: the words come from the
                // Windows spell checker (the one Chromium uses on Windows), in the same order.
                if items
                    .iter()
                    .any(|i| i.name == "spellcheck" && i.label.is_empty())
                {
                    let word = text(|p| unsafe { target.SelectionText(p) });
                    super::fill_labels(&mut items, &suggestions(word.trim()));
                }
                unsafe { args.SetHandled(true)? };
                let deferral = unsafe { args.GetDeferral()? };
                let id = NEXT.with(|n| {
                    let mut n = n.borrow_mut();
                    *n += 1;
                    *n
                });
                PENDING.with(|p| p.borrow_mut().insert(id, (args.clone(), deferral)));
                let _ = app.emit("jagnar-spelling", Asked { id, items });
                Ok(())
            }));
            let mut token = 0i64;
            let _ = unsafe { core11.add_ContextMenuRequested(&handler, &mut token) };
        });
    }

    /// The owner's pick (`command_id`, or -1 for none): WebView2 runs it and the held menu ends.
    pub fn pick(app: &tauri::AppHandle, id: u64, command_id: i32) {
        let _ = app.run_on_main_thread(move || {
            if let Some((args, deferral)) = PENDING.with(|p| p.borrow_mut().remove(&id)) {
                unsafe {
                    if command_id >= 0 {
                        let _ = args.SetSelectedCommandId(command_id);
                    }
                    let _ = deferral.Complete();
                }
            }
        });
    }
}

/// Called once the main window exists.
pub fn install(window: &tauri::WebviewWindow) {
    #[cfg(windows)]
    win::install(window);
    // WebKitGTK checks spelling only when asked to: then misspelled words are underlined as on the other systems.
    #[cfg(target_os = "linux")]
    let _ = window.with_webview(|wv| {
        use webkit2gtk::{WebContextExt, WebViewExt};
        if let Some(ctx) = wv.inner().context() {
            ctx.set_spell_checking_enabled(true);
            let lang = system::language();
            ctx.set_spell_checking_languages(&[lang.as_str()]);
        }
    });
    #[cfg(not(any(windows, target_os = "linux")))]
    let _ = window;
}

/// The system spell checker's answer for one word (Mac and Linux; on Windows the fixes come with WebView2's menu).
#[derive(Clone, Debug, Default, Serialize, PartialEq, Eq)]
pub struct Checked {
    pub wrong: bool,
    pub fixes: Vec<String>,
}

/// Mac: NSSpellChecker, the checker every Mac app uses (its language and learned words).
#[cfg(target_os = "macos")]
mod system {
    use super::Checked;
    use objc2_app_kit::NSSpellChecker;
    use objc2_foundation::{NSNotFound, NSRange, NSString};

    #[allow(unused_unsafe)]
    pub fn check(word: &str) -> Checked {
        let text = NSString::from_str(word);
        unsafe {
            let sc = NSSpellChecker::sharedSpellChecker();
            let bad = sc.checkSpellingOfString_startingAt(&text, 0);
            if bad.location == NSNotFound as usize {
                return Checked::default();
            }
            let range = NSRange::new(0, text.length());
            let fixes = sc
                .guessesForWordRange_inString_language_inSpellDocumentWithTag(range, &text, None, 0)
                .map(|list| list.iter().map(|s| s.to_string()).collect())
                .unwrap_or_default();
            Checked { wrong: true, fixes }
        }
    }

    #[allow(unused_unsafe)]
    pub fn learn(word: &str) -> Result<(), String> {
        unsafe { NSSpellChecker::sharedSpellChecker().learnWord(&NSString::from_str(word)) };
        Ok(())
    }
}

/// Linux: the system's Hunspell dictionary for the user's language (the one LibreOffice and Firefox use), with the
/// words added from Jagnar kept in its data folder.
#[cfg(target_os = "linux")]
mod system {
    use super::Checked;
    use std::sync::{Mutex, OnceLock};

    const FOLDERS: &[&str] = &[
        "/usr/share/hunspell",
        "/usr/share/myspell",
        "/usr/share/myspell/dicts",
    ];

    /// The user's language as a dictionary name ("en_US.UTF-8" becomes "en_US").
    pub fn language() -> String {
        let raw = ["LC_ALL", "LC_MESSAGES", "LANG"]
            .iter()
            .filter_map(|k| std::env::var(k).ok())
            .find(|v| !v.is_empty() && v != "C" && v != "POSIX")
            .unwrap_or_default();
        let lang = raw.split(['.', '@']).next().unwrap_or("").to_string();
        if lang.is_empty() {
            "en_US".into()
        } else {
            lang
        }
    }

    fn own_words() -> std::path::PathBuf {
        crate::paths::data_dir().join("spelling-words.txt")
    }

    fn load() -> Option<spellbook::Dictionary> {
        let lang = language();
        let base = lang.split('_').next().unwrap_or("").to_string();
        for name in [lang.as_str(), base.as_str(), "en_US"] {
            for dir in FOLDERS {
                let aff = std::path::Path::new(dir).join(format!("{name}.aff"));
                let dic = std::path::Path::new(dir).join(format!("{name}.dic"));
                let (Ok(a), Ok(d)) = (std::fs::read_to_string(&aff), std::fs::read_to_string(&dic))
                else {
                    continue;
                };
                if let Ok(mut dict) = spellbook::Dictionary::new(&a, &d) {
                    for w in std::fs::read_to_string(own_words())
                        .unwrap_or_default()
                        .lines()
                    {
                        let _ = dict.add(w.trim());
                    }
                    return Some(dict);
                }
            }
        }
        None
    }

    fn dict() -> &'static Mutex<Option<spellbook::Dictionary>> {
        static D: OnceLock<Mutex<Option<spellbook::Dictionary>>> = OnceLock::new();
        D.get_or_init(|| Mutex::new(load()))
    }

    pub fn check(word: &str) -> Checked {
        let guard = dict().lock().unwrap_or_else(|e| e.into_inner());
        let Some(d) = guard.as_ref() else {
            return Checked::default();
        };
        if d.check(word) {
            return Checked::default();
        }
        let mut fixes = Vec::new();
        d.suggest(word, &mut fixes);
        Checked { wrong: true, fixes }
    }

    pub fn learn(word: &str) -> Result<(), String> {
        use std::io::Write;
        let mut guard = dict().lock().unwrap_or_else(|e| e.into_inner());
        if let Some(d) = guard.as_mut() {
            let _ = d.add(word);
        }
        let path = own_words();
        if let Some(dir) = path.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let mut f = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(path)
            .map_err(|e| e.to_string())?;
        writeln!(f, "{word}").map_err(|e| e.to_string())
    }
}

/// Windows: the fixes come with WebView2's own menu (see `win`), so the window never asks.
#[cfg(not(any(target_os = "macos", target_os = "linux")))]
mod system {
    use super::Checked;
    pub fn check(_word: &str) -> Checked {
        Checked::default()
    }
    pub fn learn(_word: &str) -> Result<(), String> {
        Ok(())
    }
}

/// A word that may be checked: one word, letters in it, not too long (the window sends the word under the pointer).
fn checkable(word: &str) -> Option<&str> {
    let w = word.trim();
    (!w.is_empty()
        && w.chars().count() <= 64
        && !w.contains(char::is_whitespace)
        && w.chars().any(char::is_alphabetic))
    .then_some(w)
}

/// Is `word` misspelled, and the system spell checker's fixes for it (Mac and Linux).
#[tauri::command]
pub fn spelling_suggest(word: String) -> Checked {
    checkable(&word).map(system::check).unwrap_or_default()
}

/// "Add to dictionary": the system spell checker keeps `word` from now on.
#[tauri::command]
pub fn spelling_learn(word: String) -> Result<(), String> {
    let w = checkable(&word).ok_or("Not a word.")?;
    system::learn(w)
}

/// The window's answer to a "jagnar-spelling" menu: the picked command, or -1 when the menu closed without one.
#[tauri::command]
pub fn spelling_pick(app: tauri::AppHandle, id: u64, command_id: i32) {
    #[cfg(windows)]
    win::pick(&app, id, command_id);
    #[cfg(not(windows))]
    let _ = (app, id, command_id);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn item(name: &str, label: &str, id: i32) -> Item {
        Item {
            name: name.into(),
            label: label.into(),
            command_id: id,
            kind: "command".into(),
            enabled: true,
        }
    }

    /// Live 2026-12-02: WebView2 handed the three fixes for "unbeliveable" as commands 41000-41002 with empty labels.
    #[test]
    fn spelling_commands_get_the_spell_checkers_words_in_order_and_wordless_ones_go() {
        let mut items = vec![
            item("spellcheck", "", 41000),
            item("spellcheck", "", 41001),
            item("spellcheck", "", 41002),
            item("cut", "Cut", 50151),
        ];
        fill_labels(&mut items, &["unbelievable".into(), "believable".into()]);
        let got: Vec<(String, i32)> = items
            .iter()
            .map(|i| (i.label.clone(), i.command_id))
            .collect();
        assert_eq!(
            got,
            vec![
                ("unbelievable".into(), 41000),
                ("believable".into(), 41001),
                ("Cut".into(), 50151)
            ]
        );
    }

    #[test]
    fn only_one_real_word_goes_to_the_system_spell_checker() {
        assert_eq!(checkable("  unbeliveable "), Some("unbeliveable"));
        assert_eq!(checkable("don't"), Some("don't"));
        assert_eq!(checkable("été"), Some("été"));
        assert_eq!(checkable(""), None);
        assert_eq!(checkable("1234"), None);
        assert_eq!(checkable("two words"), None);
        assert_eq!(checkable(&"a".repeat(65)), None);
    }

    /// The system's own checker (Mac: NSSpellChecker; Linux: the Hunspell dictionary, when one is installed).
    #[cfg(any(target_os = "macos", target_os = "linux"))]
    #[test]
    fn the_system_spell_checker_knows_a_misspelled_word_and_its_fix() {
        #[cfg(target_os = "linux")]
        if !std::path::Path::new("/usr/share/hunspell/en_US.dic").exists() {
            return;
        }
        let got = spelling_suggest("unbeliveable".into());
        assert!(got.wrong, "{got:?}");
        assert!(got.fixes.iter().any(|f| f == "unbelievable"), "{got:?}");
        assert_eq!(spelling_suggest("believable".into()), Checked::default());
    }
    #[test]
    fn menu_labels_lose_their_access_marks() {
        assert_eq!(plain_label("&Paste"), "Paste");
        assert_eq!(plain_label("Add to &dictionary"), "Add to dictionary");
        assert_eq!(plain_label("Fish && chips"), "Fish & chips");
        assert_eq!(plain_label("unbelievable"), "unbelievable");
    }
}
