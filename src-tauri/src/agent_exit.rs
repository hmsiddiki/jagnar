//! What is kept when a chat's agent process ends (docs/PLAN-CHAT-EXIT.md steps 1 and 2): a `jagnar_exit` note with
//! its time, exit code, how it ended and the last lines of its error stream; and a question card that was still open
//! then, so answering it starts the agent again and the Inbox tells the owner once.

use serde_json::{Value, json};
use std::collections::VecDeque;
use std::sync::Mutex;

/// How many of the agent's last error-stream lines go into its exit note.
pub const EXIT_STDERR_LINES: usize = 40;
/// A question card still unanswered after this long is told in the Inbox (and on the phone).
pub const QUESTION_TELL_SECS: i64 = 600;
/// The agent's own setting that makes it write why it ends on its error stream.
pub const EXIT_CAUSE_ENV: &str = "CLAUDE_CODE_EXIT_CAUSE_ON_STDERR";

/// Keeps `line` among the last `EXIT_STDERR_LINES` error-stream lines.
pub fn keep_stderr(tail: &Mutex<VecDeque<String>>, line: &str) {
    let mut t = tail.lock().unwrap_or_else(|e| e.into_inner());
    if t.len() >= EXIT_STDERR_LINES {
        t.pop_front();
    }
    t.push_back(line.to_string());
}

/// The note stored when an agent process ends. `reason`: "stopped", "idle_close" or "self".
pub fn exit_line(at: i64, code: Option<i32>, reason: &str, stderr: &[String]) -> String {
    json!({"type": "jagnar_exit", "at": at, "code": code, "reason": reason, "stderr": stderr})
        .to_string()
}

/// A question card's questions in one line.
pub fn question_text(input: &Value) -> String {
    input["questions"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|q| q["question"].as_str())
        .collect::<Vec<_>>()
        .join(" / ")
}

/// A question card that was asked and not yet answered: told once in the Inbox when it waits long or its agent ends.
#[derive(Clone, Debug)]
pub struct OpenQuestion {
    pub session: String,
    pub text: String,
    /// When it was asked (seconds since 1970).
    pub asked: i64,
    /// Its agent process ended with it open.
    pub ended: bool,
    pub told: bool,
}

/// A question to tell the owner about.
#[derive(Clone, Debug, PartialEq)]
pub struct WaitingQuestion {
    pub session_id: String,
    pub request_id: String,
    pub text: String,
    pub ended: bool,
}

/// The Inbox key of a chat's question card (one item per card).
pub fn question_key(request_id: &str) -> String {
    format!("chat-question:{request_id}")
}

/// The Inbox item for a question card still open in chat `chat`.
pub fn question_item(q: &WaitingQuestion, chat: &str) -> crate::inbox::NewItem {
    let text: String = q.text.chars().take(2000).collect();
    crate::inbox::NewItem {
        kind_of: "info".into(),
        kind: "chats".into(),
        title: if q.ended {
            "A chat's agent ended while its question waited for you".into()
        } else {
            "A chat's question waits for you".into()
        },
        text: if chat.is_empty() {
            text
        } else {
            format!("{chat}: {text}")
        },
        key: Some(question_key(&q.request_id)),
        open: None,
        form: None,
        source: Some(
            json!({"kind": "chat-question", "sessionId": q.session_id, "requestId": q.request_id}),
        ),
    }
}

/// The question card `request_id` in a session's stored lines, when it was asked and never answered (the request).
pub fn ended_question(lines: &[String], request_id: &str) -> Option<Value> {
    let mut found = None;
    for l in lines.iter().filter(|l| l.contains(request_id)) {
        let Ok(v) = serde_json::from_str::<Value>(l) else {
            continue;
        };
        if v["request_id"] != request_id {
            continue;
        }
        if v["type"] == "control_request"
            && v["request"]["subtype"] == "can_use_tool"
            && v["request"]["tool_name"] == "AskUserQuestion"
        {
            found = Some(v["request"].clone());
        } else if v["type"] == "jagnar_permission" {
            found = None;
        }
    }
    found
}

/// The first message to an agent started again to take the answer to its question card.
pub fn answer_after_exit(request: &Value, answers: &Value) -> String {
    let mut s = String::from(
        "My answer to the question card you asked (your process ended before I answered it, so it starts again here):",
    );
    for q in request["input"]["questions"]
        .as_array()
        .into_iter()
        .flatten()
    {
        let text = q["question"].as_str().unwrap_or("");
        let a = answers[text].as_str().unwrap_or("(no answer)");
        s.push_str(&format!("\n- {text}\n  Answer: {a}"));
    }
    s
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_exit_note_keeps_the_last_stderr_lines() {
        let tail = Mutex::new(VecDeque::new());
        for i in 0..50 {
            keep_stderr(&tail, &format!("line {i}"));
        }
        let lines: Vec<String> = tail.lock().unwrap().iter().cloned().collect();
        assert_eq!(lines.len(), EXIT_STDERR_LINES);
        assert_eq!(lines[0], "line 10");
        let v: Value = serde_json::from_str(&exit_line(5, None, "self", &lines)).unwrap();
        assert_eq!(v["type"], "jagnar_exit");
        assert_eq!(v["code"], Value::Null);
        assert_eq!(v["stderr"][39], "line 49");
    }

    #[test]
    fn an_answered_question_is_no_longer_open() {
        let ask = json!({"type": "control_request", "request_id": "q1", "request": {"subtype": "can_use_tool",
            "tool_name": "AskUserQuestion", "input": {"questions": [{"question": "Which port?"}]}}})
        .to_string();
        let answered =
            json!({"type": "jagnar_permission", "request_id": "q1", "allow": true}).to_string();
        let lines = vec![ask.clone()];
        let q = ended_question(&lines, "q1").unwrap();
        assert_eq!(question_text(&q["input"]), "Which port?");
        let p = answer_after_exit(&q, &json!({"Which port?": "8080"}));
        assert!(
            p.contains("Which port?") && p.contains("Answer: 8080"),
            "{p}"
        );
        assert!(ended_question(&[ask, answered], "q1").is_none());
        assert!(ended_question(&lines, "q2").is_none());
    }
}
