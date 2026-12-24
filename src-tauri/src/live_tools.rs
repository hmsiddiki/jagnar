//! Live mode's tools (docs/PLAN-LIVE-MODE.md step 4): what the Gemini Live model may do on the screen. Clicks go by
//! the numbered control list, never by pixels from the frames. Quick acts are plain ones only; anything asked first
//! (send, post, delete, sign-up, access), any payment, password or saved sign-in goes to a screen job, whose own rules
//! ask the user (screen_loop.rs). The answer to a job's question counts only after the user spoke since it was asked.

use crate::screen::Seen;
use serde_json::{Value, json};
use std::time::Instant;

/// The tools the live model is set up with.
pub fn declarations() -> Vec<Value> {
    use crate::gemini_live::tool;
    vec![
        tool(
            "look",
            "The numbered controls of the front window (buttons, fields with their values, links, tabs, list items), as text. Call it before act: act uses these numbers.",
            json!({}),
            &[],
        ),
        tool(
            "act",
            "Plain acts on the screen by the numbers of the last look, one command per line: click 7 | double click 7 | right click 7 | type 3 \"text\" | type \"text\" (where the focus is) | press enter | press ctrl+l | scroll 12 down | open app NAME | open url https://... | focus window \"Title\". Sending, posting, deleting, paying, signing in or anything final is refused here: use do_on_screen for those.",
            json!({"commands": {"type": "STRING", "description": "Command lines"}}),
            &["commands"],
        ),
        tool(
            "do_on_screen",
            "Hands a whole job on the screen to Jagnar's screen worker (several steps, sends, sign-ins, forms). It asks the user itself before anything risky; you then read its question to the user and pass on the answer with answer_job. You are told when it ends.",
            json!({"goal": {"type": "STRING", "description": "The job in the user's words, with every detail they gave"}}),
            &["goal"],
        ),
        tool(
            "answer_job",
            "The user's answer to the screen worker's question: yes or no, as the user meant it. Only after the user answered out loud.",
            json!({"yes": {"type": "BOOLEAN"}}),
            &["yes"],
        ),
        tool("stop_job", "Stops the screen worker's job.", json!({}), &[]),
        tool(
            "stop_live",
            "Ends live mode (the user said to stop watching or stop live mode).",
            json!({}),
            &[],
        ),
    ]
}

/// What a tool call asks of the live mode's owner, beyond an answer.
#[derive(Debug, Clone, PartialEq)]
pub enum Action {
    /// Answer the call with this.
    Answer(Value),
    /// Start a screen job with this goal (answer once it started).
    StartJob(String),
    /// Pass the user's yes or no to the job.
    AnswerJob(bool),
    StopJob,
    StopLive,
}

/// A screen look or act (`screen::run`; tests put in a fake).
pub type ScreenFn = Box<dyn Fn(&str, &Value) -> Result<Value, String> + Send + Sync>;

/// At most this many controls in a look's text.
const LOOK_PARTS: usize = 250;

/// The tools' state for one live session.
pub struct Tools {
    screen: ScreenFn,
    /// The last look: act's numbers point into it.
    seen: Option<Seen>,
    /// When the screen worker last put a question to the user, and whether the user spoke since.
    asked: Option<Instant>,
    heard_since: bool,
}

impl Tools {
    pub fn new(screen: ScreenFn) -> Self {
        Tools {
            screen,
            seen: None,
            asked: None,
            heard_since: false,
        }
    }

    /// The screen worker asked the user something (its line went to the model to read out).
    pub fn job_asked(&mut self) {
        self.asked = Some(Instant::now());
        self.heard_since = false;
    }

    /// The user said something (Gemini's transcript of the user).
    pub fn heard(&mut self) {
        if self.asked.is_some() {
            self.heard_since = true;
        }
    }

    /// One tool call.
    pub fn call(&mut self, name: &str, args: &Value) -> Action {
        let s = |k: &str| args[k].as_str().unwrap_or("").trim().to_string();
        match name {
            "look" => Action::Answer(result(self.look())),
            "act" => Action::Answer(result(self.act(&s("commands")))),
            "do_on_screen" => {
                let goal = s("goal");
                if goal.is_empty() {
                    Action::Answer(json!("Nothing was started: say the job in goal."))
                } else {
                    Action::StartJob(goal)
                }
            }
            "answer_job" => {
                let Some(yes) = args["yes"].as_bool() else {
                    return Action::Answer(json!("Say yes (true) or no (false)."));
                };
                if self.asked.is_none() {
                    return Action::Answer(json!("The screen worker is not asking anything now."));
                }
                if !self.heard_since {
                    return Action::Answer(json!(
                        "Not taken: the user has not answered out loud yet. Read the question to the user and wait for the answer."
                    ));
                }
                self.asked = None;
                self.heard_since = false;
                Action::AnswerJob(yes)
            }
            "stop_job" => Action::StopJob,
            "stop_live" => Action::StopLive,
            other => Action::Answer(json!(format!("There is no tool {other}."))),
        }
    }

    fn look(&mut self) -> Result<String, String> {
        let v = (self.screen)(
            "see",
            &json!({"maxSide": 0, "windowsDeep": 1, "maxElements": LOOK_PARTS}),
        )?;
        let seen: Seen = serde_json::from_value(v).map_err(|e| e.to_string())?;
        let text = look_text(&seen);
        self.seen = Some(seen);
        Ok(text)
    }

    fn act(&mut self, commands: &str) -> Result<String, String> {
        let seen = self
            .seen
            .clone()
            .ok_or("Call look first: the numbers come from a look.")?;
        let (acts, _) = crate::screen_cmds::chat_acts(commands)?;
        if acts.is_empty() {
            return Err("No acts were given.".into());
        }
        for (i, act) in acts.iter().enumerate() {
            refuse(act, &seen).map_err(|e| format!("Nothing was done (act {}): {e}", i + 1))?;
        }
        let mut done = 0;
        for act in &acts {
            let real = crate::screen_loop::real_act(act, &seen, false)?;
            if let Err(e) = (self.screen)("act", &real) {
                return Err(format!("{done} act(s) done, then: {e}. Look again."));
            }
            done += 1;
        }
        // The screen changed: the old numbers no longer hold.
        self.seen = None;
        Ok(format!("Done ({done}). Look again before the next act."))
    }
}

fn result(r: Result<String, String>) -> Value {
    match r {
        Ok(t) => json!(t),
        Err(e) => json!(format!("Error: {e}")),
    }
}

/// Why a quick act is not done here (the same checks as a chat's screen act, with nothing ever asked here).
fn refuse(act: &Value, seen: &Seen) -> Result<(), String> {
    let kind = act["act"].as_str().unwrap_or("");
    if !matches!(
        kind,
        "click" | "move" | "scroll" | "type" | "keys" | "open" | "window"
    ) {
        return Err(format!("\"{kind}\" is not a quick act; use do_on_screen."));
    }
    if kind == "window" && act["do"] != "focus" {
        return Err("only focusing a window is a quick act; use do_on_screen.".into());
    }
    if crate::screen_loop::pays(act, seen) {
        return Err(crate::screen_loop::payment_stop(Some(act), seen));
    }
    if let Some(why) = crate::screen_loop::presses_asked(act, seen) {
        return Err(format!(
            "it presses something asked first ({why}); use do_on_screen, which asks the user."
        ));
    }
    if crate::screen_loop::act_level("", Some(act), seen) > 0 {
        return Err("it is final or risky; use do_on_screen, which asks the user.".into());
    }
    if kind == "click"
        && act["part"]
            .as_u64()
            .and_then(|n| seen.elements.get(n as usize))
            .is_some_and(|e| e.password)
    {
        return Err(
            "a password field: passwords go in only through do_on_screen (saved sign-ins).".into(),
        );
    }
    Ok(())
}

/// A look as the model reads it: the front window's title, then one line per control with its number.
pub fn look_text(seen: &Seen) -> String {
    let mut out = String::new();
    if let Some(w) = seen.windows.first() {
        out.push_str(&format!("Front window: {}\n", w.title));
    }
    for (n, e) in seen.elements.iter().enumerate().take(LOOK_PARTS) {
        let mut line = format!("{n} {}", e.role);
        if !e.name.trim().is_empty() {
            line.push_str(&format!(" \"{}\"", e.name.trim()));
        }
        if e.password {
            line.push_str(" (password)");
        } else if !e.value.trim().is_empty() {
            line.push_str(&format!(" = \"{}\"", e.value.trim()));
        }
        if let Some(s) = e.state.as_deref().filter(|s| !s.is_empty()) {
            line.push_str(&format!(" [{s}]"));
        }
        if e.focused {
            line.push_str(" (focused)");
        }
        if !e.enabled {
            line.push_str(" (disabled)");
        }
        out.push_str(&line);
        out.push('\n');
    }
    if seen.elements.is_empty() {
        out.push_str("No controls could be read here: describe what the frames show instead.\n");
    }
    for n in &seen.notes {
        out.push_str(&format!("Note: {n}\n"));
    }
    out
}

#[cfg(test)]
#[path = "live_tools_tests.rs"]
mod tests;
