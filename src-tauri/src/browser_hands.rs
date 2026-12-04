//! Off-screen tasks (owner design 2026-12-04 ~15:30: most tasks run off-screen and never wait): the screen loop's
//! hands on Jagnar's own headless browser instead of the owner's screen. A look is the page as the loop knows a
//! screen: one window (the page), its parts from the page itself (links, buttons, fields, text) with places in the
//! page's picture, and a "document" part holding the page's address, so a saved sign-in is still typed only on its
//! own site. Acts are the loop's acts done in the page: click, type, keys, scroll, open a web address.
//!
//! Each task (or skill) keeps its own browser profile under the data folder, so a site it signed in to stays signed
//! in for the next run; when it is signed out, the loop signs in again from the credential store (sign_in act).

use crate::browser::Browser;
use crate::screen_loop::ScreenFn;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::Duration;

/// The kept profiles' folder (one per task or skill).
pub const PROFILES: &str = "browser-profiles";

/// What the page helper gives: the page's parts, as the loop's look wants them.
const LOOK_JS: &str = r#"(() => {
  const W = innerWidth, H = innerHeight, out = [];
  const seen = new Set();
  const txt = (s) => (s || "").replace(/\s+/g, " ").trim();
  const visible = (el, r) => {
    if (r.width < 2 || r.height < 2 || r.bottom < 0 || r.right < 0 || r.top > H || r.left > W) return false;
    const st = getComputedStyle(el);
    return st.visibility !== "hidden" && st.display !== "none" && st.opacity !== "0";
  };
  const nameOf = (el) => {
    const l = el.getAttribute("aria-label");
    if (l) return txt(l);
    if (el.labels && el.labels.length) return txt(el.labels[0].innerText);
    const by = el.getAttribute("aria-labelledby");
    if (by) { const t = by.split(/\s+/).map((id) => document.getElementById(id)?.innerText || "").join(" "); if (txt(t)) return txt(t); }
    return txt(el.getAttribute("placeholder") || el.getAttribute("title") || el.getAttribute("alt") || el.innerText || el.getAttribute("name") || (el.type === "submit" || el.type === "button" ? el.value : ""));
  };
  const roleOf = (el) => {
    const r = el.getAttribute("role"), tag = el.tagName.toLowerCase(), t = (el.type || "").toLowerCase();
    if (r === "button" || tag === "button" || (tag === "input" && ["button", "submit", "reset", "image"].includes(t))) return "button";
    if (r === "link" || (tag === "a" && el.hasAttribute("href"))) return "hyperlink";
    if (r === "checkbox" || r === "switch" || (tag === "input" && t === "checkbox")) return "check box";
    if (r === "radio" || (tag === "input" && t === "radio")) return "radio button";
    if (r === "tab") return "tab item";
    if (r === "menuitem") return "menu item";
    if (r === "option") return "list item";
    if (tag === "select" || r === "combobox" || r === "listbox") return "combo box";
    if (tag === "textarea" || el.isContentEditable || r === "textbox" || r === "searchbox" || (tag === "input" && !["hidden", "file", "range", "color"].includes(t))) return "edit";
    if (/^h[1-6]$/.test(tag)) return "heading";
    return "text";
  };
  const add = (el, role) => {
    if (seen.has(el) || out.length >= 250) return;
    const r = el.getBoundingClientRect();
    if (!visible(el, r)) return;
    seen.add(el);
    const password = el.tagName === "INPUT" && (el.type || "").toLowerCase() === "password";
    let value = "";
    if (role === "edit" && !password) value = el.isContentEditable ? el.innerText : el.value;
    if (role === "combo box" && el.tagName === "SELECT") value = el.selectedOptions?.[0]?.innerText || "";
    const p = { role, name: nameOf(el).slice(0, 300), value: txt(value).slice(0, 300),
      x: Math.round(r.left), y: Math.round(r.top), width: Math.round(r.width), height: Math.round(r.height),
      enabled: !el.disabled && el.getAttribute("aria-disabled") !== "true", focused: document.activeElement === el, password };
    if (role === "check box" || role === "radio button") p.state = (el.checked || el.getAttribute("aria-checked") === "true") ? "on" : "off";
    if (role === "text" || role === "heading") { p.name = txt(el.innerText).slice(0, 300); if (!p.name) { seen.delete(el); return; } }
    out.push(p);
  };
  document.querySelectorAll('a[href],button,input,select,textarea,[contenteditable="true"],[role=button],[role=link],[role=checkbox],[role=switch],[role=radio],[role=tab],[role=menuitem],[role=option],[role=combobox],[role=textbox],[role=searchbox]').forEach((el) => add(el, roleOf(el)));
  // Text the user may want read: headings, paragraphs, list items, table cells, labels and messages in view.
  document.querySelectorAll("h1,h2,h3,h4,p,li,td,th,label,dt,dd,[role=alert],[role=status],blockquote,pre,figcaption").forEach((el) => {
    if (el.querySelector("a[href],button,input,select,textarea")) return;
    add(el, /^H[1-6]$/.test(el.tagName) ? "heading" : "text");
  });
  return { title: document.title, url: location.href, parts: out };
})()"#;

/// The loop's look and act functions on a headless browser in the given profile folder (started at the first look,
/// ended when the hands are dropped).
pub fn screen(profile: PathBuf) -> ScreenFn {
    let browser: Mutex<Option<Browser>> = Mutex::new(None);
    Box::new(move |op, args| {
        let mut slot = browser.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_none() {
            *slot = Some(Browser::launch_in(Some(&profile))?);
        }
        let b = slot.as_mut().expect("started above");
        match op {
            "see" => see(b),
            "act" => act(b, args),
            _ => Err(format!("Off-screen jobs cannot \"{op}\".")),
        }
    })
}

/// The profile folder for a task or skill (its name made safe for a folder).
pub fn profile_for(data: &Path, key: &str) -> PathBuf {
    let safe: String = key
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() || c == '-' {
                c
            } else {
                '_'
            }
        })
        .take(80)
        .collect();
    data.join(PROFILES).join(if safe.is_empty() {
        "default".into()
    } else {
        safe
    })
}

/// Removes a task's or skill's kept profile (its sign-ins), when the task or skill is removed.
pub fn forget(data: &Path, key: &str) {
    let _ = std::fs::remove_dir_all(profile_for(data, key));
}

/// The page as a look (`screen::Seen`'s shape).
fn see(b: &mut Browser) -> Result<Value, String> {
    let page = b.eval(LOOK_JS)?;
    let (w, h) = b.viewport;
    let png = b
        .call("Page.captureScreenshot", json!({"format": "png"}))
        .ok()
        .and_then(|r| r["data"].as_str().map(String::from))
        .unwrap_or_default();
    let title = page["title"].as_str().unwrap_or("").to_string();
    let url = page["url"].as_str().unwrap_or("").to_string();
    Ok(look_of(&title, &url, &page["parts"], (w, h), png))
}

/// The look from what the page helper gave (kept apart from the browser for tests).
fn look_of(title: &str, url: &str, parts: &Value, (w, h): (u32, u32), png: String) -> Value {
    let (w, h) = (w as i32, h as i32);
    let mut elements = vec![json!({
        "window": 1, "role": "document", "name": title, "value": url,
        "x": 0, "y": 0, "width": w, "height": h, "enabled": true, "focused": false,
    })];
    for p in parts.as_array().into_iter().flatten() {
        let mut e = p.clone();
        e["window"] = json!(1);
        if e["password"] == true {
            e["value"] = json!("");
        }
        elements.push(e);
    }
    json!({
        "screens": [{"index": 0, "primary": true, "x": 0, "y": 0, "width": w, "height": h, "scale": 1.0, "png": png}],
        "windows": [{"id": 1, "title": if title.is_empty() { url } else { title }, "app": "off-screen browser",
            "pid": 0, "x": 0, "y": 0, "width": w, "height": h, "focused": true, "minimized": false, "maximized": false}],
        "elements": elements,
        "notes": [
            "This job runs off-screen, in Jagnar's own browser page (no desktop, no other apps or windows, nobody watching): open web addresses with {\"act\":\"open\",\"what\":\"url\",\"target\":\"https://...\"}; scroll to see more of the page. The page's address is the \"document\" part's value.",
            "Nobody can answer a question here: an act that must be asked ends the job, and the user is told what it needs."
        ],
    })
}

/// One act in the page.
fn act(b: &mut Browser, a: &Value) -> Result<Value, String> {
    let num = |k: &str| a[k].as_f64().unwrap_or(0.0);
    match a["act"].as_str().unwrap_or("") {
        "click" => {
            let (x, y) = (num("x"), num("y"));
            let count = a["count"].as_u64().unwrap_or(1).clamp(1, 3);
            let button = if a["button"] == "right" {
                "right"
            } else {
                "left"
            };
            b.call(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseMoved", "x": x, "y": y}),
            )?;
            for n in 1..=count {
                for kind in ["mousePressed", "mouseReleased"] {
                    b.call(
                        "Input.dispatchMouseEvent",
                        json!({"type": kind, "x": x, "y": y, "button": button, "clickCount": n}),
                    )?;
                }
            }
            let _ = b.settle(Duration::from_secs(5));
            Ok(Value::Null)
        }
        "move" => Ok(Value::Null),
        "scroll" => {
            b.call(
                "Input.dispatchMouseEvent",
                json!({"type": "mouseWheel", "x": num("x"), "y": num("y"),
                    "deltaX": num("dx") * 100.0, "deltaY": num("dy") * 100.0}),
            )?;
            std::thread::sleep(Duration::from_millis(300));
            Ok(Value::Null)
        }
        "type" => {
            let text = a["text"].as_str().unwrap_or("");
            for (i, line) in text.split('\n').enumerate() {
                if i > 0 {
                    b.press_enter()?;
                }
                if !line.is_empty() {
                    b.insert_text(line)?;
                }
            }
            if text.contains('\n') {
                let _ = b.settle(Duration::from_secs(5));
            }
            Ok(Value::Null)
        }
        "keys" => {
            let keys = a["keys"].as_str().unwrap_or("");
            for combo in keys.split_whitespace() {
                press(b, combo)?;
            }
            let _ = b.settle(Duration::from_secs(5));
            Ok(Value::Null)
        }
        "open" => {
            if a["what"] != "url" {
                return Err(
                    "Off-screen there is only the browser page: open web addresses (what: url)."
                        .into(),
                );
            }
            let target = a["target"].as_str().unwrap_or("").trim();
            if target.is_empty() {
                return Err("No address was given.".into());
            }
            let url = if target.contains("://") || target.starts_with("about:") {
                target.to_string()
            } else {
                format!("https://{target}")
            };
            b.open(&url)?;
            Ok(Value::Null)
        }
        "drag" => {
            Err("Dragging is not done off-screen; find another way (a field, a button).".into())
        }
        "window" => Err("Off-screen there is one page and no windows.".into()),
        other => Err(format!("Off-screen jobs cannot do \"{other}\".")),
    }
}

/// One key or combination ("enter", "ctrl+a", "shift+tab") in the page.
fn press(b: &mut Browser, combo: &str) -> Result<(), String> {
    let (modifiers, key) = combo_parts(combo)?;
    let (k, code, vk, text) = key_info(&key)?;
    // Editing shortcuts are commands in a headless page (a plain ctrl+a key does not select there).
    let command = match (modifiers, key.as_str()) {
        (2, "a") => Some("selectAll"),
        (2, "c") => Some("copy"),
        (2, "v") => Some("paste"),
        (2, "x") => Some("cut"),
        (2, "z") => Some("undo"),
        _ => None,
    };
    let mut down = json!({"type": "keyDown", "key": k, "code": code, "windowsVirtualKeyCode": vk, "modifiers": modifiers});
    if modifiers & 2 == 0
        && let Some(t) = &text
    {
        down["text"] = json!(t);
    }
    if let Some(c) = command {
        down["commands"] = json!([c]);
    }
    b.call("Input.dispatchKeyEvent", down)?;
    b.call(
        "Input.dispatchKeyEvent",
        json!({"type": "keyUp", "key": k, "code": code, "windowsVirtualKeyCode": vk, "modifiers": modifiers}),
    )?;
    Ok(())
}

/// The modifiers (CDP: alt 1, ctrl 2, meta 4, shift 8) and the key of "ctrl+shift+t".
fn combo_parts(combo: &str) -> Result<(u32, String), String> {
    let mut modifiers = 0;
    let mut key = String::new();
    for part in combo.to_lowercase().split('+').filter(|p| !p.is_empty()) {
        match part {
            "ctrl" | "control" => modifiers |= 2,
            "shift" => modifiers |= 8,
            "alt" | "option" => modifiers |= 1,
            "cmd" | "command" | "meta" | "win" | "super" => modifiers |= 4,
            k => key = k.to_string(),
        }
    }
    if key.is_empty() {
        return Err(format!("\"{combo}\" names no key."));
    }
    Ok((modifiers, key))
}

/// A key's DevTools name, code, Windows key number and the text it types.
fn key_info(key: &str) -> Result<(String, String, u32, Option<String>), String> {
    let named = |k: &str, vk: u32, text: Option<&str>| {
        Ok((k.to_string(), k.to_string(), vk, text.map(String::from)))
    };
    match key {
        "enter" | "return" => named("Enter", 13, Some("\r")),
        "tab" => named("Tab", 9, None),
        "esc" | "escape" => named("Escape", 27, None),
        "backspace" | "back" => named("Backspace", 8, None),
        "delete" | "del" => named("Delete", 46, None),
        "space" | "spacebar" => Ok((" ".into(), "Space".into(), 32, Some(" ".into()))),
        "home" => named("Home", 36, None),
        "end" => named("End", 35, None),
        "pageup" | "pgup" => named("PageUp", 33, None),
        "pagedown" | "pgdn" => named("PageDown", 34, None),
        "up" | "arrowup" => named("ArrowUp", 38, None),
        "down" | "arrowdown" => named("ArrowDown", 40, None),
        "left" | "arrowleft" => named("ArrowLeft", 37, None),
        "right" | "arrowright" => named("ArrowRight", 39, None),
        k if k.chars().count() == 1 => {
            let c = k.chars().next().expect("one char");
            if c.is_ascii_alphabetic() {
                let up = c.to_ascii_uppercase();
                Ok((
                    c.to_string(),
                    format!("Key{up}"),
                    up as u32,
                    Some(c.to_string()),
                ))
            } else if c.is_ascii_digit() {
                Ok((
                    c.to_string(),
                    format!("Digit{c}"),
                    c as u32,
                    Some(c.to_string()),
                ))
            } else {
                Ok((c.to_string(), String::new(), 0, Some(c.to_string())))
            }
        }
        other => Err(format!("The key \"{other}\" is not known off-screen.")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_page_is_a_look_the_loop_reads() {
        let parts = json!([
            {"role": "edit", "name": "Email", "value": "a@example.test", "x": 10, "y": 20, "width": 200, "height": 30, "enabled": true, "focused": true, "password": false},
            {"role": "edit", "name": "Password", "value": "leaked?", "x": 10, "y": 60, "width": 200, "height": 30, "enabled": true, "focused": false, "password": true},
            {"role": "button", "name": "Pay now", "x": 10, "y": 100, "width": 80, "height": 30, "enabled": true, "focused": false, "password": false}
        ]);
        let v = look_of(
            "Shop",
            "https://shop.example.test/cart",
            &parts,
            (1280, 800),
            String::new(),
        );
        let seen: crate::screen::Seen = serde_json::from_value(v).unwrap();
        assert_eq!(seen.windows.len(), 1);
        assert_eq!(seen.elements[0].role, "document");
        assert_eq!(seen.elements[0].value, "https://shop.example.test/cart");
        assert!(seen.elements[2].password && seen.elements[2].value.is_empty());
        // The sign-in check reads the page's address from it.
        assert!(crate::skills::front_page_is(&seen, "shop.example.test").is_ok());
        assert!(crate::skills::front_page_is(&seen, "other.example.test").is_err());
        // The payment guard still sees the button.
        let click = json!({"act": "click", "part": 3});
        assert!(crate::screen_loop::pays(&click, &seen));
        let (look, _) = crate::screen_loop::describe(&seen);
        assert!(look.contains("runs off-screen"));
    }

    #[test]
    fn keys_and_profiles() {
        assert_eq!(combo_parts("ctrl+shift+t").unwrap(), (10, "t".into()));
        assert!(combo_parts("ctrl+").is_err());
        assert_eq!(key_info("enter").unwrap().2, 13);
        assert_eq!(key_info("a").unwrap().1, "KeyA");
        assert_eq!(key_info("space").unwrap().0, " ");
        assert!(key_info("hyper").is_err());
        let d = Path::new("/data");
        assert_eq!(
            profile_for(d, "task-1a/b"),
            d.join(PROFILES).join("task-1a_b")
        );
        assert_eq!(profile_for(d, ""), d.join(PROFILES).join("default"));
    }
}
