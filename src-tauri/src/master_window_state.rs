// The state of Jagnar's own window as text (step 78). The accessibility tree of a webview misses most of the window's
// inner parts, so a look at Jagnar's own window asks the window itself: the master sends a numbered question to every
// window that follows it (`window_state_watch`), the window in front (the one with focus) answers at once with `front: true` (`window_state_answer`); the others
// answer with `front: false` (or without the flag, as older windows do) and are taken only when no front window
// answers within a short moment. `window_state` hands the text back. No window following, or none answering in time, is told plainly.

use super::inbox_cmds::InboxWatchers;
use super::{Master, Streams, opt, s};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc;
use std::time::{Duration, Instant};

/// How long a window has to answer.
const ANSWER_WAIT: Duration = Duration::from_secs(2);

/// How long a window that is not in front is held back, in case the one in front answers.
const FRONT_GRACE: Duration = Duration::from_millis(300);

/// What is said when no window follows the master.
pub const NO_WINDOW: &str = "No Jagnar window is open.";

/// The windows that follow this master for the question, and the questions waiting for an answer.
#[derive(Default)]
pub struct WindowAsks {
    pub watchers: InboxWatchers,
    waiting: Mutex<HashMap<u64, mpsc::Sender<(String, bool)>>>,
    next: AtomicU64,
}

impl WindowAsks {
    fn waiting(&self) -> std::sync::MutexGuard<'_, HashMap<u64, mpsc::Sender<(String, bool)>>> {
        self.waiting.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// Asks every following window and waits for the answer of the one in front (else the first other answer): `{"window": false, "text": ...}` when none
    /// follows, an error when none answers in time.
    pub fn ask(&self, wait: Duration) -> Result<Value, String> {
        let id = self.next.fetch_add(1, Ordering::SeqCst) + 1;
        let (tx, rx) = mpsc::channel();
        self.waiting().insert(id, tx);
        let reached = self.watchers.reach(&json!({"ask": id}));
        let answer = if reached == 0 {
            None
        } else {
            Some(Self::pick(&rx, wait))
        };
        self.waiting().remove(&id);
        match answer {
            None => Ok(json!({"window": false, "text": NO_WINDOW})),
            Some(Ok(text)) => Ok(json!({"window": true, "text": text})),
            Some(Err(_)) => Err("The Jagnar window did not answer in time.".into()),
        }
    }

    /// A front answer at once; a first answer from a window that is not in front waits `FRONT_GRACE` (within `wait`)
    /// for a front one.
    fn pick(rx: &mpsc::Receiver<(String, bool)>, wait: Duration) -> Result<String, ()> {
        let start = Instant::now();
        let (text, front) = rx.recv_timeout(wait).map_err(|_| ())?;
        if front {
            return Ok(text);
        }
        let until = start + wait;
        let hold = (Instant::now() + FRONT_GRACE).min(until);
        while let Some(left) = hold.checked_duration_since(Instant::now()) {
            match rx.recv_timeout(left) {
                Ok((front_text, true)) => return Ok(front_text),
                Ok(_) => {}
                Err(_) => break,
            }
        }
        Ok(text)
    }

    fn answer(&self, id: u64, text: String, front: bool) -> bool {
        self.waiting()
            .get(&id)
            .is_some_and(|tx| tx.send((text, front)).is_ok())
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
                    .answer(
                        args["id"].as_u64().unwrap_or(0),
                        s(args, "text"),
                        args["front"].as_bool().unwrap_or(false),
                    )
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
                a.answer(id, "Open view: chat".into(), true);
            });
            true
        }));
        let v = asks.ask(Duration::from_secs(2)).unwrap();
        assert_eq!(v["window"], true);
        assert_eq!(v["text"], "Open view: chat");

        let quiet = WindowAsks::default();
        quiet.watchers.add(Sink::new(|_: Value| true));
        assert!(quiet.ask(Duration::from_millis(50)).is_err());
        assert!(!quiet.answer(99, "late".into(), true));
    }

    /// Two windows follow: the one in front wins whichever answers first; with none in front the first answer is
    /// taken after the short hold; a window answering without the flag counts as not in front.
    fn two_windows(first: (&'static str, bool), second: (&'static str, bool), gap: u64) -> Value {
        let asks = std::sync::Arc::new(WindowAsks::default());
        for (text, front, delay) in [(first.0, first.1, 0), (second.0, second.1, gap)] {
            let again = asks.clone();
            asks.watchers.add(Sink::new(move |v: Value| {
                let (a, id) = (again.clone(), v["ask"].as_u64().unwrap());
                std::thread::spawn(move || {
                    std::thread::sleep(Duration::from_millis(delay));
                    a.answer(id, text.into(), front);
                });
                true
            }));
        }
        asks.ask(Duration::from_secs(2)).unwrap()
    }

    #[test]
    fn the_window_in_front_answers_even_when_another_answers_first() {
        let v = two_windows(("back", false), ("front", true), 100);
        assert_eq!(v["text"], "front");
        let v = two_windows(("front", true), ("back", false), 100);
        assert_eq!(v["text"], "front");
    }

    #[test]
    fn without_a_front_answer_the_first_other_one_is_taken_after_the_hold() {
        let started = Instant::now();
        let v = two_windows(("one", false), ("two", false), 50);
        assert_eq!(v["text"], "one");
        assert!(started.elapsed() >= FRONT_GRACE);
        // A front answer later than the hold is too late.
        let v = two_windows(("back", false), ("front", true), 1000);
        assert_eq!(v["text"], "back");
    }

    #[test]
    fn an_answer_without_the_flag_counts_as_not_in_front() {
        let m = Master::open(tempfile::tempdir().unwrap().path()).unwrap();
        let none = |_: &str| Sink::new(|_: Value| true);
        let taken = m
            .window_state("window_state_answer", &json!({"id": 5, "text": "x"}), &none)
            .unwrap();
        assert_eq!(taken["taken"], false);
        let (tx, rx) = mpsc::channel();
        m.window_asks.waiting().insert(5, tx);
        m.window_state("window_state_answer", &json!({"id": 5, "text": "x"}), &none)
            .unwrap();
        assert_eq!(rx.recv().unwrap(), ("x".to_string(), false));
    }
}
