//! The screen's command language: one command per line, each run as soon as its line is written (screen_loop.rs).
//!
//! ```text
//! click 7                    click part 7 (also: click 7 right, double click 7, click 0 640 360 = screen x y)
//! type 3 "text"              click part 3, then type the text ("\n" is Enter); type "text" types where the focus is
//! press enter                keys: press ctrl+l, press tab tab
//! scroll 12 down             scroll over part 12 (down, up, left, right; a number after it = how far, default 3)
//! open app Chrome            open app NAME, open url https://..., open path /a/file
//! focus window "Mail"        bring the window whose title has this to the front
//! sign_in example.com user   type the saved sign-in's user (or password) into the focused field
//! fill card 5 number         click part 5, type the saved card's number (expiry, month, year, cvc, name; the card's
//!                            last four digits after it when several are saved); fill code 6 asks the owner to say a
//!                            one-time code and types it
//! wait 2                     wait seconds (1 to 10), then look again
//! wait text "Sent"           wait until the text shows (at most 20 s), then look again
//! look                       end the row here and look again
//! say "Opening Mail"         a short line said aloud
//! ask send 9 "Send it?"      ask the user first; on a yes click part 9 (why: send, post, add, delete, submit, close,
//!                            sign_up, access, sign_in, pay, other); ask send "Send it?" asks with nothing to press
//! ask admin "May I ...?"     ask to use windows run as administrator
//! done "result"              the goal is met
//! fail "why"                 it cannot be done
//! ```
//!
//! Each line becomes the same act JSON the JSON replies use (screen_loop.rs SYSTEM), so the acts, their checks and
//! their questions are the very same.

use serde_json::{Value, json};

/// One command line, read.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// Acts done one after another (`type 3 "x"` is a click and a type).
    Acts(Vec<Value>),
    Ask {
        why: String,
        say: String,
        act: Option<Value>,
    },
    Admin {
        say: String,
    },
    Wait {
        secs: u64,
    },
    WaitText {
        text: String,
    },
    Look,
    Say(String),
    Done(String),
    Fail(String),
}

impl Cmd {
    /// Whether the screen must be looked at again before anything after this line: it opens or moves something,
    /// asks the user, waits, or ends the job. Lines after it in the same reply are not done.
    pub fn ends_row(&self) -> bool {
        match self {
            Cmd::Acts(acts) => acts.iter().any(|a| {
                matches!(
                    a["act"].as_str(),
                    Some("open" | "scroll" | "window" | "drag")
                ) || (a["act"] == "fill" && a["what"] == "code")
            }),
            Cmd::Say(_) => false,
            _ => true,
        }
    }
}

/// The whys an `ask` may give (screen_loop.rs SYSTEM).
use crate::skills::WHYS;

/// The words of a line: plain words, and quoted text ("..." with \" \\ \n \t inside) kept as one.
fn words(line: &str) -> Result<Vec<(String, bool)>, String> {
    let mut out = Vec::new();
    let mut chars = line.chars().peekable();
    while let Some(&c) = chars.peek() {
        if c.is_whitespace() {
            chars.next();
            continue;
        }
        if c == '"' {
            chars.next();
            let mut s = String::new();
            let mut closed = false;
            while let Some(c) = chars.next() {
                match c {
                    '"' => {
                        closed = true;
                        break;
                    }
                    '\\' => match chars.next() {
                        Some('n') => s.push('\n'),
                        Some('t') => s.push('\t'),
                        Some(o) => s.push(o),
                        None => return Err("a quote ends in \\".into()),
                    },
                    o => s.push(o),
                }
            }
            if !closed {
                return Err("a quote is not closed".into());
            }
            out.push((s, true));
        } else {
            let mut s = String::new();
            while let Some(&c) = chars.peek() {
                if c.is_whitespace() {
                    break;
                }
                s.push(c);
                chars.next();
            }
            out.push((s, false));
        }
    }
    Ok(out)
}

fn number(w: Option<&(String, bool)>, what: &str) -> Result<i64, String> {
    w.filter(|(_, quoted)| !quoted)
        .and_then(|(s, _)| s.parse::<i64>().ok())
        .ok_or_else(|| format!("{what} must be a number"))
}

fn quoted(w: Option<&(String, bool)>, what: &str) -> Result<String, String> {
    match w {
        Some((s, true)) => Ok(s.clone()),
        _ => Err(format!("{what} must be in quotes")),
    }
}

/// The rest of the words as one text: a quote, or the plain words joined.
fn rest(ws: &[(String, bool)]) -> String {
    match ws {
        [(s, true)] => s.clone(),
        _ => ws
            .iter()
            .map(|(s, _)| s.as_str())
            .collect::<Vec<_>>()
            .join(" "),
    }
}

/// A click on a part or a place: `7`, `7 right`, `0 640 360`, `0 640 360 right`.
fn click(ws: &[(String, bool)], count: u64) -> Result<Value, String> {
    let nums: Vec<i64> = ws
        .iter()
        .take_while(|(s, q)| !q && s.parse::<i64>().is_ok())
        .map(|(s, _)| s.parse().unwrap_or(0))
        .collect();
    let mut act = match nums.as_slice() {
        [part] if *part >= 0 => json!({"act": "click", "part": part}),
        [screen, x, y] => json!({"act": "click", "screen": screen, "x": x, "y": y}),
        _ => return Err("click needs a part number, or a screen number and x y".into()),
    };
    for (w, _) in &ws[nums.len()..] {
        match w.as_str() {
            "right" => act["button"] = json!("right"),
            "middle" => act["button"] = json!("middle"),
            "twice" => act["count"] = json!(2),
            other => return Err(format!("click does not know \"{other}\"")),
        }
    }
    if count > 1 {
        act["count"] = json!(count);
    }
    Ok(act)
}

/// Reads one line. `Ok(None)` for an empty line or a note (`#` or `//`).
pub fn parse_line(line: &str) -> Result<Option<Cmd>, String> {
    let line = line.trim();
    if line.is_empty() || line.starts_with('#') || line.starts_with("//") {
        return Ok(None);
    }
    // A list mark or a code fence the model may add.
    let line = line.trim_start_matches(['-', '*', '>']).trim();
    if line.starts_with("```") || line.is_empty() {
        return Ok(None);
    }
    let ws = words(line)?;
    let Some((head, false)) = ws.first().cloned() else {
        return Err("a line starts with a command word".into());
    };
    let args = &ws[1..];
    let cmd = match head.to_lowercase().as_str() {
        "click" => Cmd::Acts(vec![click(args, 1)?]),
        "double" if args.first().is_some_and(|(w, q)| !q && w == "click") => {
            Cmd::Acts(vec![click(&args[1..], 2)?])
        }
        "right" if args.first().is_some_and(|(w, q)| !q && w == "click") => {
            let mut a = click(&args[1..], 1)?;
            a["button"] = json!("right");
            Cmd::Acts(vec![a])
        }
        "move" => {
            let mut a = click(args, 1)?;
            a["act"] = json!("move");
            Cmd::Acts(vec![a])
        }
        "type" => match args {
            [(text, true)] => Cmd::Acts(vec![json!({"act": "type", "text": text})]),
            [part, text] => Cmd::Acts(vec![
                json!({"act": "click", "part": number(Some(part), "the part")?}),
                json!({"act": "type", "text": quoted(Some(text), "the text")?}),
            ]),
            _ => return Err("type needs \"text\", or a part number and \"text\"".into()),
        },
        "press" | "keys" | "key" => {
            if args.is_empty() {
                return Err("press needs keys, like press enter".into());
            }
            Cmd::Acts(vec![json!({"act": "keys", "keys": rest(args)})])
        }
        "scroll" => {
            let part = number(args.first(), "scroll's part")?;
            let way = args.get(1).map(|(w, _)| w.as_str()).unwrap_or("down");
            let by = match args.get(2) {
                Some(w) => number(Some(w), "how far")?,
                None => 3,
            };
            let mut a = json!({"act": "scroll", "part": part});
            match way {
                "down" => a["dy"] = json!(by),
                "up" => a["dy"] = json!(-by),
                "right" => a["dx"] = json!(by),
                "left" => a["dx"] = json!(-by),
                other => {
                    return Err(format!(
                        "scroll goes down, up, left or right, not \"{other}\""
                    ));
                }
            }
            Cmd::Acts(vec![a])
        }
        "open" => {
            let what = args.first().map(|(w, _)| w.as_str()).unwrap_or("");
            if !matches!(what, "app" | "url" | "path") || args.len() < 2 {
                return Err("open needs app NAME, url ADDRESS or path PATH".into());
            }
            Cmd::Acts(vec![
                json!({"act": "open", "what": what, "target": rest(&args[1..])}),
            ])
        }
        "focus" => {
            let args = match args.first() {
                Some((w, false)) if w == "window" => &args[1..],
                _ => args,
            };
            match args {
                [(id, false)] if id.parse::<u64>().is_ok() => Cmd::Acts(vec![
                    json!({"act": "window", "id": id.parse::<u64>().unwrap_or(0), "do": "focus"}),
                ]),
                [] => return Err("focus needs a window title in quotes or a window id".into()),
                _ => Cmd::Acts(vec![
                    json!({"act": "window", "title": rest(args), "do": "focus"}),
                ]),
            }
        }
        "sign_in" => match args {
            [(site, false), (field, false)] if field == "user" || field == "password" => {
                Cmd::Acts(vec![
                    json!({"act": "sign_in", "site": site, "field": field}),
                ])
            }
            _ => return Err("sign_in needs a site and user or password".into()),
        },
        // Voice hands step 6: Jagnar types a saved card's field, or a one-time code the owner says, into part N
        // (or where the focus is); the model never sees the value.
        "fill" => {
            let what = args
                .first()
                .filter(|(_, q)| !q)
                .map(|(w, _)| w.to_lowercase());
            let rest_args = &args[1.min(args.len())..];
            let (part, more) = match rest_args.first() {
                Some((n, false)) if n.parse::<u64>().is_ok() && n.len() < 6 => {
                    (n.parse::<u64>().ok(), &rest_args[1..])
                }
                _ => (None, rest_args),
            };
            let mut fill = match what.as_deref() {
                Some("card") => {
                    let (field, end) = match more {
                        [(f, false)] => (f.to_lowercase(), String::new()),
                        [(f, false), (e, false)]
                            if e.len() == 4 && e.chars().all(|c| c.is_ascii_digit()) =>
                        {
                            (f.to_lowercase(), e.clone())
                        }
                        _ => {
                            return Err(
                                "fill card needs a field: fill card 5 number (expiry, month, year, cvc, name), then the card's last four digits when several are saved".into(),
                            );
                        }
                    };
                    if !crate::skills::CARD_FIELDS.contains(&field.as_str()) {
                        return Err(format!(
                            "a card has no field \"{field}\" (number, expiry, month, year, cvc, name)"
                        ));
                    }
                    json!({"act": "fill", "what": "card", "field": field, "card": end})
                }
                Some("code") if more.is_empty() => json!({"act": "fill", "what": "code"}),
                _ => return Err("fill needs card or code: fill card 5 number, fill code 6".into()),
            };
            match part {
                Some(n) => {
                    fill["part"] = json!(n);
                    Cmd::Acts(vec![json!({"act": "click", "part": n}), fill])
                }
                None => Cmd::Acts(vec![fill]),
            }
        }
        "wait" => match args {
            [(w, false), text] if w == "text" => Cmd::WaitText {
                text: quoted(Some(text), "the text")?,
            },
            [n] => Cmd::Wait {
                secs: number(Some(n), "wait's seconds")?.clamp(1, 10) as u64,
            },
            _ => return Err("wait needs seconds, or text \"words\"".into()),
        },
        "look" => Cmd::Look,
        "say" => Cmd::Say(rest(args)),
        "done" => Cmd::Done(rest(args)),
        "fail" => Cmd::Fail(rest(args)),
        "ask" => {
            let why = args
                .first()
                .filter(|(_, q)| !q)
                .map(|(w, _)| w.to_lowercase())
                .ok_or("ask needs a why first, like ask send 9 \"Send the mail?\"")?;
            let say = match args.last() {
                Some((s, true)) => s.clone(),
                _ => return Err("ask ends with the question in quotes".into()),
            };
            if why == "admin" {
                Cmd::Admin { say }
            } else if WHYS.contains(&why.as_str()) {
                let mut middle = &args[1..args.len() - 1];
                // The press may be written as a click line (live on Zorin 2026-12-19: ask pay click 0 462 335 "Pay?").
                if let [(w, false), more @ ..] = middle
                    && w == "click"
                    && !more.is_empty()
                {
                    middle = more;
                }
                let act = match middle {
                    [] => None,
                    [(w, false), more @ ..] if w == "press" && !more.is_empty() => {
                        Some(json!({"act": "keys", "keys": rest(more)}))
                    }
                    _ => Some(click(middle, 1)?),
                };
                Cmd::Ask { why, say, act }
            } else {
                return Err(format!("\"{why}\" is not a why ({})", WHYS.join(", ")));
            }
        }
        other => return Err(format!("\"{other}\" is not a command")),
    };
    Ok(Some(cmd))
}

/// The words a command line starts with.
const COMMAND_WORDS: [&str; 20] = [
    "click", "double", "right", "move", "type", "press", "keys", "key", "scroll", "open", "focus",
    "sign_in", "fill", "wait", "look", "say", "done", "fail", "ask", "-",
];

/// Whether a line is meant as a command (its first word is a command word), so a mistake in it matters; other lines
/// (a sentence the model wrote before its commands) are notes, left out.
pub fn meant_as_command(line: &str) -> bool {
    let first = line
        .trim()
        .trim_start_matches(['-', '*', '>'])
        .split_whitespace()
        .next()
        .unwrap_or("")
        .to_lowercase();
    COMMAND_WORDS.contains(&first.as_str())
}

/// Command lines for a chat's `screen_act`: the acts in order, and the question of an asked act (`ask send 9 "Send
/// it?"` becomes the click with `"why": "send"`, and its question is the call's `say`). A line that changes the screen
/// must be the last one; waits go to screen_wait, looks to screen_look, and a chat answers in words instead of done or
/// fail.
pub fn chat_acts(text: &str) -> Result<(Vec<Value>, Option<String>), String> {
    let mut acts = Vec::new();
    let mut say = None;
    let mut ended: Option<String> = None;
    for line in text.lines() {
        let Some(cmd) = parse_line(line).map_err(|e| format!("\"{}\": {e}", line.trim()))? else {
            continue;
        };
        if let Some(last) = &ended {
            return Err(format!(
                "\"{last}\" changes the screen, so nothing may come after it in the same call; look again, then send \"{}\".",
                line.trim()
            ));
        }
        match &cmd {
            Cmd::Acts(a) if a.iter().any(|x| x["act"] == "fill" && x["what"] == "code") => {
                return Err("A one-time code is the user's to type: ask them in words to type it (or to say it to the voice), then look again.".into());
            }
            Cmd::Acts(a) => acts.extend(a.iter().cloned()),
            Cmd::Ask {
                why,
                say: q,
                act: Some(a),
            } => {
                let mut a = a.clone();
                a["why"] = json!(why);
                acts.push(a);
                say = Some(q.clone());
            }
            Cmd::Ask { act: None, .. } | Cmd::Admin { .. } => {
                return Err(
                    "In a chat, ask the user in words; an ask line needs a part or keys to press."
                        .into(),
                );
            }
            Cmd::Say(_) => continue,
            Cmd::Wait { .. } | Cmd::WaitText { .. } => {
                return Err("Use screen_wait to wait for something on the screen.".into());
            }
            Cmd::Look => return Err("Use screen_look to look again.".into()),
            Cmd::Done(_) | Cmd::Fail(_) => {
                return Err(
                    "done and fail are for the voice's screen jobs; in a chat, answer in words."
                        .into(),
                );
            }
        }
        if cmd.ends_row() {
            ended = Some(line.trim().to_string());
        }
    }
    if acts.is_empty() {
        return Err("No act lines were given.".into());
    }
    Ok((acts, say))
}

/// Whether a reply is in the command language rather than one JSON step: its first character is not `{` (or a
/// made-up tool call's `<`, read by the JSON path). None while nothing but space has come.
pub fn is_commands(text: &str) -> Option<bool> {
    let c = text.trim_start().chars().next()?;
    Some(!matches!(c, '{' | '<'))
}

/// Cuts a reply that is still being written into whole lines: `take` gets the whole text so far and gives the lines
/// completed since the last call; `finish` gives the last line when the reply has ended.
#[derive(Debug, Default)]
pub struct Lines {
    used: usize,
}

impl Lines {
    pub fn take(&mut self, all: &str) -> Vec<String> {
        let Some(new) = all.get(self.used..) else {
            return Vec::new();
        };
        let Some(last) = new.rfind('\n') else {
            return Vec::new();
        };
        self.used += last + 1;
        new[..last].split('\n').map(str::to_string).collect()
    }

    pub fn finish(&mut self, all: &str) -> Option<String> {
        let tail = all.get(self.used..)?.trim();
        self.used = all.len();
        (!tail.is_empty()).then(|| tail.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn one(line: &str) -> Cmd {
        parse_line(line).unwrap().unwrap()
    }

    #[test]
    fn good_lines_become_the_json_acts() {
        assert_eq!(
            one("click 7"),
            Cmd::Acts(vec![json!({"act": "click", "part": 7})])
        );
        assert_eq!(
            one("click 7 right"),
            Cmd::Acts(vec![json!({"act": "click", "part": 7, "button": "right"})])
        );
        assert_eq!(
            one("double click 4"),
            Cmd::Acts(vec![json!({"act": "click", "part": 4, "count": 2})])
        );
        assert_eq!(
            one("click 0 640 360"),
            Cmd::Acts(vec![
                json!({"act": "click", "screen": 0, "x": 640, "y": 360})
            ])
        );
        assert_eq!(
            one(r#"type 3 "Test Customer\nnext""#),
            Cmd::Acts(vec![
                json!({"act": "click", "part": 3}),
                json!({"act": "type", "text": "Test Customer\nnext"})
            ])
        );
        assert_eq!(
            one(r#"type "say \"hi\"""#),
            Cmd::Acts(vec![json!({"act": "type", "text": "say \"hi\""})])
        );
        assert_eq!(
            one("press ctrl+l"),
            Cmd::Acts(vec![json!({"act": "keys", "keys": "ctrl+l"})])
        );
        assert_eq!(
            one("scroll 12 up 5"),
            Cmd::Acts(vec![json!({"act": "scroll", "part": 12, "dy": -5})])
        );
        assert_eq!(
            one("open app Google Chrome"),
            Cmd::Acts(vec![
                json!({"act": "open", "what": "app", "target": "Google Chrome"})
            ])
        );
        assert_eq!(
            one(r#"focus window "Mail""#),
            Cmd::Acts(vec![
                json!({"act": "window", "title": "Mail", "do": "focus"})
            ])
        );
        assert_eq!(
            one("sign_in example.com password"),
            Cmd::Acts(vec![
                json!({"act": "sign_in", "site": "example.com", "field": "password"})
            ])
        );
        assert_eq!(one("wait 30"), Cmd::Wait { secs: 10 });
        assert_eq!(
            one(r#"wait text "Sent""#),
            Cmd::WaitText {
                text: "Sent".into()
            }
        );
        assert_eq!(one("look"), Cmd::Look);
        assert_eq!(
            one(r#"say "Opening Mail""#),
            Cmd::Say("Opening Mail".into())
        );
        assert_eq!(
            one(r#"done "The mail is sent.""#),
            Cmd::Done("The mail is sent.".into())
        );
        assert_eq!(one("fail no network"), Cmd::Fail("no network".into()));
        assert_eq!(
            one(r#"ask send 9 "Send the mail to Sam?""#),
            Cmd::Ask {
                why: "send".into(),
                say: "Send the mail to Sam?".into(),
                act: Some(json!({"act": "click", "part": 9}))
            }
        );
        assert_eq!(
            one(r#"ask pay click 0 462 335 "Pay $49.99?""#),
            Cmd::Ask {
                why: "pay".into(),
                say: "Pay $49.99?".into(),
                act: Some(json!({"act": "click", "screen": 0, "x": 462, "y": 335}))
            }
        );
        assert_eq!(
            one(r#"ask close press cmd+w "Close the window?""#),
            Cmd::Ask {
                why: "close".into(),
                say: "Close the window?".into(),
                act: Some(json!({"act": "keys", "keys": "cmd+w"}))
            }
        );
        assert_eq!(
            one(r#"ask admin "May I use administrator windows?""#),
            Cmd::Admin {
                say: "May I use administrator windows?".into()
            }
        );
        // List marks, notes and empty lines.
        assert_eq!(
            one("- click 2"),
            Cmd::Acts(vec![json!({"act": "click", "part": 2})])
        );
        assert_eq!(parse_line("  ").unwrap(), None);
        assert_eq!(parse_line("# next the form").unwrap(), None);
        assert_eq!(parse_line("```").unwrap(), None);
    }

    #[test]
    fn fill_lines_name_the_field_never_a_value() {
        assert_eq!(
            one("fill card 5 number"),
            Cmd::Acts(vec![
                json!({"act": "click", "part": 5}),
                json!({"act": "fill", "what": "card", "field": "number", "card": "", "part": 5}),
            ])
        );
        assert_eq!(
            one("fill card 6 CVC 4417"),
            Cmd::Acts(vec![
                json!({"act": "click", "part": 6}),
                json!({"act": "fill", "what": "card", "field": "cvc", "card": "4417", "part": 6}),
            ])
        );
        assert_eq!(
            one("fill card expiry"),
            Cmd::Acts(vec![
                json!({"act": "fill", "what": "card", "field": "expiry", "card": ""})
            ])
        );
        let code = one("fill code 8");
        assert!(code.ends_row(), "a code waits for the owner: {code:?}");
        assert!(!one("fill card 5 number").ends_row());
        for (line, says) in [
            ("fill card 5 pin", "no field"),
            ("fill card 5", "needs a field"),
            ("fill card 5 number 4111111111111111", "needs a field"),
            ("fill 5 number", "card or code"),
            ("fill code 5 123456", "card or code"),
        ] {
            let e = parse_line(line).unwrap_err();
            assert!(e.contains(says), "{line}: {e}");
        }
        let e = chat_acts("click 4\nfill code 5").unwrap_err();
        assert!(e.contains("user's to type"), "{e}");
        let (acts, _) = chat_acts("fill card 5 number").unwrap();
        assert_eq!(acts[1]["act"], "fill");
    }

    #[test]
    fn bad_lines_say_what_is_wrong() {
        for (line, says) in [
            ("click", "part number"),
            ("click seven", "part number"),
            ("click 7 sideways", "sideways"),
            (r#"type 3 text"#, "quotes"),
            (r#"type "open"#, "not closed"),
            ("scroll 2 around", "around"),
            ("open thing x", "open needs"),
            ("ask buy 3 \"Buy?\"", "not a why"),
            ("ask send 3", "question in quotes"),
            ("jump 3", "not a command"),
            ("\"click\" 3", "command word"),
        ] {
            let e = parse_line(line).unwrap_err();
            assert!(e.contains(says), "{line}: {e}");
        }
    }

    #[test]
    fn rows_end_at_lines_that_change_the_screen() {
        assert!(!one("click 3").ends_row());
        assert!(!one(r#"type 3 "x""#).ends_row());
        assert!(!one("say hi").ends_row());
        for line in [
            "open url https://x.org",
            "scroll 1 down",
            "focus window Mail",
            "look",
            "wait 2",
            "done ok",
            "ask send 3 \"Send?\"",
        ] {
            assert!(one(line).ends_row(), "{line}");
        }
    }

    #[test]
    fn chat_lines_become_screen_act_acts() {
        let (acts, say) = chat_acts("click 3\ntype 4 \"Test Customer\"\npress tab").unwrap();
        assert_eq!(acts.len(), 4);
        assert_eq!(say, None);
        let (acts, say) = chat_acts(r#"ask send 9 "Send the mail to Sam?""#).unwrap();
        assert_eq!(
            acts,
            vec![json!({"act": "click", "part": 9, "why": "send"})]
        );
        assert_eq!(say.as_deref(), Some("Send the mail to Sam?"));
        for (text, says) in [
            (
                "open url https://x.test\nclick 2",
                "nothing may come after it",
            ),
            ("wait 2", "screen_wait"),
            ("look", "screen_look"),
            ("done \"ok\"", "answer in words"),
            ("ask other \"Go on?\"", "in words"),
            ("say hi", "No act lines"),
            ("jump", "not a command"),
        ] {
            let e = chat_acts(text).unwrap_err();
            assert!(e.contains(says), "{text}: {e}");
        }
    }

    #[test]
    fn sentences_are_notes_and_commands_are_not() {
        assert!(meant_as_command("click seven"));
        assert!(meant_as_command("- type 3 \"x\""));
        assert!(meant_as_command("Done \"ok\""));
        assert!(!meant_as_command("The mail seems to be open already."));
        assert!(!meant_as_command("I'll click the link."));
    }

    #[test]
    fn partial_lines_wait_for_their_end() {
        let mut l = Lines::default();
        assert!(l.take("click").is_empty());
        assert_eq!(l.take("click 3\ntype 3 \"he"), vec!["click 3"]);
        assert!(l.take("click 3\ntype 3 \"he").is_empty());
        assert_eq!(
            l.take("click 3\ntype 3 \"hello\"\npress enter\nlo"),
            vec!["type 3 \"hello\"", "press enter"]
        );
        assert_eq!(
            l.finish("click 3\ntype 3 \"hello\"\npress enter\nlook"),
            Some("look".into())
        );
        assert_eq!(
            l.finish("click 3\ntype 3 \"hello\"\npress enter\nlook"),
            None
        );
        assert_eq!(is_commands("  \n"), None);
        assert_eq!(is_commands(" {\"say\":"), Some(false));
        assert_eq!(is_commands("<invoke"), Some(false));
        assert_eq!(is_commands("click 3"), Some(true));
    }
}
