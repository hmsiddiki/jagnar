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
    #[cfg(not(windows))]
    let _ = window;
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
    fn menu_labels_lose_their_access_marks() {
        assert_eq!(plain_label("&Paste"), "Paste");
        assert_eq!(plain_label("Add to &dictionary"), "Add to dictionary");
        assert_eq!(plain_label("Fish && chips"), "Fish & chips");
        assert_eq!(plain_label("unbelievable"), "unbelievable");
    }
}
