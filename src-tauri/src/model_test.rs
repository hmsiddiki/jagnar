//! O2-C: a model is tried with a real call before it is used. One tiny "reply OK" message said little: a router that
//! picks a provider per call (OmniRoute's auto/best-chaos) passed it, then failed the first real question (o2a-7). The
//! test is now one small agent turn as the Qanuvi agent sends it: its whole system prompt and every tool, a question
//! that needs a file read, the file's words handed back as the tool result, and an answer that must use them. A model
//! passes only when it calls a tool, its call is well formed, and its answer carries the words. Routers that choose a
//! provider for each call must pass twice.

use crate::llm::{self, Endpoint, Failure, Reply};
use serde_json::{Value, json};
use std::time::{Duration, Instant};

/// The file the test asks about, and the words "in" it (handed back as the tool result).
const FILE: &str = "qanuvi-check.txt";
const WORDS: &str = "blue heron 417";

/// Tool rounds the model may take before it must answer (a careful model may look around once more).
const ROUNDS: usize = 3;

/// Models whose name means "a provider is chosen for each call": one pass says nothing about the next call.
pub fn routes_per_call(name: &str) -> bool {
    let n = name.to_ascii_lowercase();
    n == "openrouter/free" || n.starts_with("auto") || n.ends_with("/auto") || n.contains("chaos")
}

/// Tries `model` with a real agent call (twice for a router): Ok with the seconds the slowest pass took, or why it
/// does not do the agent's work.
pub fn real_call(ep: Endpoint, model: String) -> Result<f64, String> {
    let limit = Duration::from_secs(if ep.is_local() { 300 } else { 120 });
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let tools = crate::local_agent::tool_definitions(false);
        let system = crate::local_agent::test_system_prompt(&model);
        let passes = if routes_per_call(&model) { 2 } else { 1 };
        let mut slowest = 0.0f64;
        let mut r = Ok(0.0);
        for _ in 0..passes {
            let start = Instant::now();
            let mut ask = |messages: &[Value]| {
                llm::chat(
                    &ep,
                    &model,
                    messages,
                    &tools,
                    &crate::local_agent::TOOL_NAMES,
                    &mut |_| {},
                )
            };
            if let Err(e) = turn(&system, &mut ask) {
                r = Err(e);
                break;
            }
            slowest = slowest.max(start.elapsed().as_secs_f64());
            r = Ok(slowest);
        }
        let _ = tx.send(r);
    });
    rx.recv_timeout(limit)
        .unwrap_or_else(|_| Err(format!("no answer within {} seconds", limit.as_secs())))
}

/// One test turn through `ask` (the model's answer to the messages so far): Ok when the model read the file through
/// a tool and answered with its words.
pub fn turn(
    system: &str,
    ask: &mut dyn FnMut(&[Value]) -> Result<Reply, Failure>,
) -> Result<(), String> {
    let mut messages = vec![
        json!({"role": "system", "content": system}),
        json!({"role": "user", "content": format!(
            "What does the file {FILE} say? Read it with a tool, then answer with its words only."
        )}),
    ];
    let mut read = false;
    for _ in 0..ROUNDS {
        let reply = ask(&messages).map_err(|f| f.reason)?;
        if reply.calls.is_empty() {
            let text = reply.text.trim();
            if text.is_empty() {
                return Err("an empty answer".into());
            }
            if !read {
                return Err(format!(
                    "it answered without calling a tool, so it cannot do the agent's work: \"{}\"",
                    short(text)
                ));
            }
            if !has_words(text) {
                return Err(format!(
                    "its answer did not use what the tool gave it: \"{}\"",
                    short(text)
                ));
            }
            return Ok(());
        }
        let mut msg = json!({"role": "assistant", "content": reply.text});
        msg["tool_calls"] = Value::Array(
            reply
                .calls
                .iter()
                .map(|c| json!({"id": c.id, "type": "function", "function": {"name": c.name, "arguments": c.input.to_string()}}))
                .collect(),
        );
        messages.push(msg);
        for c in &reply.calls {
            if !crate::local_agent::TOOL_NAMES.contains(&c.name.as_str())
                || c.input.get("_unparsed").is_some()
            {
                return Err(format!(
                    "its tool call was broken ({})",
                    if c.name.is_empty() {
                        "no tool name"
                    } else {
                        c.name.as_str()
                    }
                ));
            }
            // Whatever it looked at, the answer is the file's words (a listing or search finds the file too).
            let content = if c.input.to_string().contains("qanuvi-check") {
                read = true;
                format!("{WORDS}\n")
            } else {
                format!("{FILE}\n")
            };
            messages.push(
                json!({"role": "tool", "tool_call_id": c.id, "name": c.name, "content": content}),
            );
        }
    }
    Err(if read {
        "it kept calling tools and never answered".into()
    } else {
        "it never read the file it was asked about".into()
    })
}

fn has_words(text: &str) -> bool {
    let t = text.to_ascii_lowercase();
    t.contains("heron") && t.contains("417")
}

fn short(text: &str) -> String {
    let one: String = text.split_whitespace().collect::<Vec<_>>().join(" ");
    if one.chars().count() > 80 {
        format!("{}…", one.chars().take(80).collect::<String>())
    } else {
        one
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::llm::{FailKind, ToolCall};

    fn says(text: &str) -> Reply {
        Reply {
            text: text.into(),
            ..Default::default()
        }
    }

    fn calls(name: &str, input: Value) -> Reply {
        Reply {
            calls: vec![ToolCall {
                id: "c1".into(),
                name: name.into(),
                input,
            }],
            ..Default::default()
        }
    }

    /// Runs a test turn against scripted answers; also answers what the model was shown on its last call.
    fn script(answers: Vec<Result<Reply, Failure>>) -> (Result<(), String>, Vec<Value>) {
        let mut answers = answers.into_iter();
        let mut last = Vec::new();
        let r = turn("system", &mut |m: &[Value]| {
            last = m.to_vec();
            answers.next().unwrap_or_else(|| Ok(says("")))
        });
        (r, last)
    }

    #[test]
    fn passes_a_model_that_reads_and_answers_with_the_words() {
        let (r, seen) = script(vec![
            Ok(calls("Read", json!({"file_path": "qanuvi-check.txt"}))),
            Ok(says("The file says: Blue heron 417.")),
        ]);
        assert_eq!(r, Ok(()));
        // The tool result went back under the call's id.
        let tool = seen.iter().find(|m| m["role"] == "tool").unwrap();
        assert_eq!(tool["tool_call_id"], "c1");
        assert!(tool["content"].as_str().unwrap().contains(WORDS));
    }

    #[test]
    fn lets_a_model_look_around_first() {
        let (r, _) = script(vec![
            Ok(calls("Glob", json!({"pattern": "*.txt"}))),
            Ok(calls("read_lines", json!({"path": "qanuvi-check.txt"}))),
            Ok(says("blue heron 417")),
        ]);
        assert_eq!(r, Ok(()));
    }

    #[test]
    fn fails_what_the_old_test_passed() {
        // o2a-7: a router that answered "OK" (or an error as text) without any tool call.
        let (r, _) = script(vec![Ok(says("OK"))]);
        assert!(r.unwrap_err().contains("without calling a tool"));
        let (r, _) = script(vec![Ok(says("All chaos panel models failed"))]);
        assert!(r.unwrap_err().contains("without calling a tool"));
    }

    #[test]
    fn fails_a_broken_call_a_wrong_answer_and_a_provider_error() {
        let (r, _) = script(vec![Ok(calls("Read", json!({"_unparsed": "{file"})))]);
        assert!(r.unwrap_err().contains("broken"));
        let (r, _) = script(vec![Ok(calls("open_file", json!({})))]);
        assert!(r.unwrap_err().contains("broken (open_file)"));
        let (r, _) = script(vec![
            Ok(calls("Read", json!({"file_path": "qanuvi-check.txt"}))),
            Ok(says("I could not read it.")),
        ]);
        assert!(r.unwrap_err().contains("did not use"));
        let (r, _) = script(vec![
            Ok(calls("Read", json!({"file_path": "qanuvi-check.txt"}))),
            Err(Failure {
                kind: FailKind::Down,
                reason: "upstream 503".into(),
            }),
        ]);
        assert_eq!(r, Err("upstream 503".into()));
        let (r, _) = script(vec![
            Ok(calls("Glob", json!({"pattern": "*"}))),
            Ok(calls("Glob", json!({"pattern": "*"}))),
            Ok(calls("Glob", json!({"pattern": "*"}))),
        ]);
        assert!(r.unwrap_err().contains("never read"));
    }

    #[test]
    fn knows_routers() {
        for n in ["auto/best-chaos", "auto", "openrouter/free", "x/auto"] {
            assert!(routes_per_call(n), "{n}");
        }
        for n in ["qwen/qwen3-coder:free", "gemini-2.5-flash", "qanuvi-free"] {
            assert!(!routes_per_call(n), "{n}");
        }
    }

    #[test]
    fn the_test_uses_the_agents_real_prompt_and_tools() {
        let p = crate::local_agent::test_system_prompt("x/model");
        assert!(p.contains("You are the Qanuvi agent") && p.contains("x/model"));
        assert_eq!(
            crate::local_agent::tool_definitions(false)
                .as_array()
                .unwrap()
                .len(),
            crate::local_agent::TOOL_NAMES.len()
        );
    }

    /// Run by hand against real providers, with this machine's kept keys:
    /// QANUVI_LIVE_MODELS="id|kind|url|model;..." cargo test --lib model_test::tests::live -- --ignored --nocapture
    #[test]
    #[ignore]
    fn live() {
        let specs = std::env::var("QANUVI_LIVE_MODELS").unwrap_or_default();
        for spec in specs.split(';').filter(|s| !s.trim().is_empty()) {
            let p: Vec<&str> = spec.trim().splitn(4, '|').collect();
            let ep: Endpoint =
                serde_json::from_value(json!({"id": p[0], "kind": p[1], "url": p[2]})).unwrap();
            let ep = crate::model_keys::with_key(ep);
            let r = real_call(ep, p[3].to_string());
            println!("LIVE {} {}: {r:?}", p[0], p[3]);
        }
    }
}
