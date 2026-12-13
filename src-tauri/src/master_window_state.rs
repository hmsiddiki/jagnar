// The state of Jagnar's own window as text (step 78). The accessibility tree of a webview misses most of the window's
// inner parts, so a look at Jagnar's own window asks the window itself: the master sends a numbered question to every
// window that follows it (`window_state_watch`), the first window to answer (`window_state_answer`) gives its text, and
// `window_state` hands it back. No window following, or none answering in time, is told plainly.

use super::inbox_cmds::InboxWatchers;
use super::{Master, Streams, opt, s};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::Duration;

/// How long a window has to answer.
const ANSWER_WAIT: Duration = Duration::from_secs(2);

/// What is said when no window follows the master.
pub const NO_WINDOW: &str = "No Jagnar window is open.";

/// The windows that follow this master for the question, and the questions waiting for an answer.
#[derive(Default)]
pub struct WindowAsks {
    pub watchers: InboxWatchers,
    waiting: Mutex<HashMap<u64, mpsc::Sender<String>>>,
    next: AtomicU64,
}

impl WindowAsks {
    fn waiting(&self) -> std::sync::MutexGuard<'_, HashMap<u64, mpsc::Sender<String>>> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Asks every following window and waits for the first answer: `{"window": false, "text": ...}` when none
    /// follows, an error when none answers in time.
    pub fn ask(&self, wait: Duration) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = mpsc::channel();
        self.waiting().insert(id, tx);
        let reached = self.watchers.reach(&json!({"ask": id}));
        let answer = if reached == 0 {
            None
        } else {
            Some(rx.recv_timeout(wait))
        };
        self.waiting().remove(&id);
        match answer {
            None => Ok(json!({"window": false, "text": NO_WINDOW})),
            Some(Ok(text)) => Ok(json!({"window": true, "text": text})),
            Some(Err(_)) => Err("The Jagnar window did not answer in time.".into()),
        }
    }

    fn answer(&self, id: u64, text: String) -> bool {
        self.waiting()
            .get(&id)
            .is_some_and(|tx| tx.send(text).is_ok())
    }
}

impl Master {
    /// The `window_state*` commands.
    pub(super) fn window_state(
        &self,
        cmd: &str,
        args: &Value,
        stream: Streams,
    ) -> Result<Value, String> {
        match cmd {
            "window_state_watch" => {
                if let Some(name) = opt(args, "onEvent").filter(|n| !n.is_empty()) {
                    self.window_asks.watchers.add(stream(&name));
                }
                Ok(Value::Null)
            }
            "window_state_answer" => Ok(json!({
                "taken": self
                    .window_asks
                    .answer(args["id"].as_u64().unwrap_or(0), s(args, "text"))
            })),
            "window_state" => self.window_asks.ask(ANSWER_WAIT),
            other => Err(format!("Unknown command: {other}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::sink::Sink;

    #[test]
    fn no_window_following_is_said_plainly() {
        let asks = WindowAsks::default();
        let v = asks.ask(Duration::from_millis(50)).unwrap();
        assert_eq!(v["window"], false);
        assert_eq!(v["text"], NO_WINDOW);
    }

    #[test]
    fn a_following_window_answers_and_a_silent_one_times_out() {
        let asks = std::sync::Arc::new(WindowAsks::default());
        let again = asks.clone();
        asks.watchers.add(Sink::new(move |v: Value| {
            let (a, id) = (again.clone(), v["ask"].as_u64().unwrap());
            std::thread::spawn(move || {
                a.answer(id, "Open view: chat".into());
            });
            true
        }));
        let v = asks.ask(Duration::from_secs(2)).unwrap();
        assert_eq!(v["window"], true);
        assert_eq!(v["text"], "Open view: chat");

        let quiet = WindowAsks::default();
        quiet.watchers.add(Sink::new(|_: Value| true));
        assert!(quiet.ask(Duration::from_millis(50)).is_err());
        assert!(!quiet.answer(99, "late".into()));
    }
}
