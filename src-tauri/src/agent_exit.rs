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
    /// The card's questions as the agent asked them (each with its options), for the Inbox item's form.
    pub questions: Value,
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
    /// The card's questions as the agent asked them.
    pub questions: Value,
    pub ended: bool,
}

/// The Inbox key of a chat's question card (one item per card).
pub fn question_key(request_id: &str) -> String {
    format!("chat-question:{request_id}")
}

/// What the Inbox item of a card whose agent ended says happens on an answer (as `Agents::answer_or_resume` does).
pub const ENDED_NOTE: &str = "Its agent has ended: your answer starts it again in that chat, with your answer as its first message.";

/// A card's questions in words, one per line, each with its options (for the phone and the terminal, which show the
/// item's text and one answer box).
pub fn questions_in_words(questions: &Value) -> String {
    let mut out = Vec::new();
    for q in questions.as_array().into_iter().flatten() {
        let Some(text) = q["question"].as_str().filter(|t| !t.trim().is_empty()) else {
            continue;
        };
        let options: Vec<&str> = q["options"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|o| o["label"].as_str())
            .collect();
        if options.is_empty() {
            out.push(text.to_string());
        } else {
            let several = if q["multiSelect"] == true {
                " (one or several)"
            } else {
                ""
            };
            out.push(format!(
                "{text}\n  Options{several}: {}",
                options.join(", ")
            ));
        }
    }
    out.join("\n")
}

/// The Inbox item for a question card still open in chat `chat`: an answer item whose form carries the card's
/// questions, so it is answered in the Inbox as in the chat (the window shows the same card; the phone and the
/// terminal answer in words, which go to every question).
pub fn question_item(q: &WaitingQuestion, chat: &str) -> crate::inbox::NewItem {
    let mut words = questions_in_words(&q.questions);
    if words.is_empty() {
        words = q.text.clone();
    }
    if !chat.is_empty() {
        words = format!("{chat}:\n{words}");
    }
    if q.ended {
        words = format!("{words}\n\n{ENDED_NOTE}");
    }
    let text: String = words.chars().take(2000).collect();
    crate::inbox::NewItem {
        kind_of: "answer".into(),
        kind: "chats".into(),
        title: if q.ended {
            "A chat's agent ended while its question waited for you".into()
        } else {
            "A chat's question waits for you".into()
        },
        text,
        key: Some(question_key(&q.request_id)),
        open: None,
        form: Some(json!({
            "type": "chat-question", "questions": q.questions, "ended": q.ended, "chat": chat,
            "text": "Your answer", "choices": [{"id": "go", "label": "Send answer"}],
        })),
        source: Some(
            json!({"kind": "chat-question", "sessionId": q.session_id, "requestId": q.request_id}),
        ),
    }
}

/// The session and request of a chat question card's Inbox item; None for any other item.
pub fn chat_question_of(item: &crate::inbox::InboxItem) -> Option<(String, String)> {
    let s = item
        .source
        .as_ref()
        .filter(|s| s["kind"] == "chat-question")?;
    Some((
        s["sessionId"].as_str()?.to_string(),
        s["requestId"].as_str()?.to_string(),
    ))
}

/// The card's answers from an Inbox answer, keyed by the question's text as the chat card sends them: `answers` as
/// the window's card gives them, else the typed words (phone, terminal) for every question.
pub fn inbox_answers(form: Option<&Value>, answer: &Value) -> Result<Value, String> {
    if let Some(given) = answer["answers"].as_object() {
        if given
            .values()
            .any(|v| v.as_str().is_some_and(|t| !t.trim().is_empty()))
        {
            return Ok(Value::Object(given.clone()));
        }
        return Err("Write or pick an answer first.".into());
    }
    let words = answer["text"].as_str().unwrap_or("").trim();
    if words.is_empty() {
        return Err("Write or pick an answer first.".into());
    }
    let mut out = serde_json::Map::new();
    for q in form
        .and_then(|f| f["questions"].as_array())
        .into_iter()
        .flatten()
    {
        if let Some(text) = q["question"].as_str() {
            out.insert(text.to_string(), json!(words));
        }
    }
    if out.is_empty() {
        return Err("This card's questions are not known here; answer it in its chat.".into());
    }
    Ok(Value::Object(out))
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

    fn two_questions() -> Value {
        json!([
            {"question": "Which port?", "header": "Port", "multiSelect": false,
             "options": [{"label": "8080", "description": ""}, {"label": "3000", "description": ""}]},
            {"question": "Which checks?", "header": "Checks", "multiSelect": true,
             "options": [{"label": "Lint", "description": ""}, {"label": "Tests", "description": ""}]},
        ])
    }

    fn waiting(ended: bool) -> WaitingQuestion {
        WaitingQuestion {
            session_id: "s1".into(),
            request_id: "q1".into(),
            text: "Which port? / Which checks?".into(),
            questions: two_questions(),
            ended,
        }
    }

    #[test]
    fn a_waiting_card_is_an_inbox_question_with_its_questions_as_the_form() {
        let item = question_item(&waiting(false), "First chat");
        assert_eq!(item.kind_of, "answer");
        let form = item.form.as_ref().unwrap();
        assert_eq!(form["type"], "chat-question");
        assert_eq!(form["questions"], two_questions());
        assert_eq!(form["ended"], false);
        assert_eq!(form["chat"], "First chat");
        // The phone and the terminal show the text and one answer box with one button.
        assert_eq!(form["choices"][0]["id"], "go");
        assert!(form["text"].is_string());
        assert!(
            item.text.starts_with("First chat:")
                && item.text.contains("Which port?\n  Options: 8080, 3000")
                && item
                    .text
                    .contains("Which checks?\n  Options (one or several): Lint, Tests"),
            "{}",
            item.text
        );
        assert!(!item.text.contains(ENDED_NOTE));
        let ended = question_item(&waiting(true), "");
        assert!(ended.text.contains(ENDED_NOTE), "{}", ended.text);
        assert_eq!(ended.form.unwrap()["ended"], true);
    }

    #[test]
    fn inbox_answers_follow_the_card() {
        let form = json!({"questions": two_questions()});
        // The window's card: one answer per question, several picks in one.
        let given = json!({"choice": "go", "answers": {"Which port?": "8080", "Which checks?": "Lint, Tests"}});
        assert_eq!(
            inbox_answers(Some(&form), &given).unwrap(),
            given["answers"]
        );
        // Words typed on the phone answer every question.
        let typed = json!({"choice": "go", "text": " use 8080, run both "});
        assert_eq!(
            inbox_answers(Some(&form), &typed).unwrap(),
            json!({"Which port?": "use 8080, run both", "Which checks?": "use 8080, run both"})
        );
        assert!(inbox_answers(Some(&form), &json!({"choice": "go"})).is_err());
        assert!(inbox_answers(Some(&form), &json!({"answers": {"Which port?": " "}})).is_err());
        assert!(inbox_answers(None, &typed).is_err());
    }

    #[test]
    fn only_a_chat_cards_item_names_its_session() {
        let new = question_item(&waiting(false), "");
        let item = crate::inbox::InboxItem {
            id: "i1".into(),
            at: 0,
            kind_of: new.kind_of,
            kind: new.kind,
            title: new.title,
            text: new.text,
            read: false,
            key: new.key,
            open: None,
            form: new.form,
            source: new.source,
            status: "open".into(),
            answer: None,
            answered_by: None,
            answered_at: None,
            machine: None,
        };
        assert_eq!(
            chat_question_of(&item),
            Some(("s1".to_string(), "q1".to_string()))
        );
        let other = crate::inbox::InboxItem {
            source: Some(json!({"kind": "hold"})),
            ..item
        };
        assert_eq!(chat_question_of(&other), None);
    }
}
