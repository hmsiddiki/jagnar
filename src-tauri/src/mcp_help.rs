//! PLAN-SELF 4: `jagnar_help`, the chats' answer to "how do I ... in Jagnar". The user guide (help/guide.md) is kept in
//! the app; its "## " sections are scored against the question by the words they share (heading words weigh more) and
//! the best one to three come back, so a chat never guesses about Jagnar.

use serde_json::{Value, json};
use std::collections::{HashMap, HashSet};

const GUIDE: &str = include_str!("help/guide.md");

/// The most text one answer carries.
const CAP: usize = 3000;
const SHOWN: usize = 3;
const HEADING_WEIGHT: usize = 5;
/// A word counts in a section's text at most this often.
const BODY_MAX: usize = 3;

const NOTHING: &str = "Nothing in the guide about that; check Settings or ask the user.";

/// Words too common to say what a question is about.
const COMMON: [&str; 44] = [
    "the", "and", "for", "how", "can", "you", "what", "where", "when", "why", "who", "which",
    "does", "with", "from", "into", "this", "that", "there", "here", "are", "was", "will", "would",
    "should", "could", "have", "has", "not", "but", "its", "it's", "jagnar", "use", "get", "set",
    "make", "want", "need", "some", "any", "about", "please", "way",
];

pub fn tool_def() -> Value {
    json!({
        "name": "jagnar_help",
        "description": "How Jagnar itself works and how to do something in it (projects, chats, plans and running them, the voice and wake word, screen jobs, web search, reminders, tasks, skills, linked machines, the phone app, settings, updates): answers from Jagnar's own user guide. Use it for any question about Jagnar instead of guessing.",
        "inputSchema": {"type": "object", "properties": {
            "question": {"type": "string", "description": "What the user wants to know, in English words."}
        }, "required": ["question"]}
    })
}

/// A word without its ending ("plans", "running" and "run" count as the same).
fn stem(word: &str) -> String {
    let mut w = word.to_string();
    if w.len() > 5 && w.ends_with("ing") {
        w.truncate(w.len() - 3);
        let b = w.as_bytes();
        if b.len() > 2 && b[b.len() - 1] == b[b.len() - 2] && !b"ls".contains(&b[b.len() - 1]) {
            w.pop();
        }
    } else if w.len() > 3 && w.ends_with('s') && !w.ends_with("ss") {
        w.pop();
    }
    w
}

fn words(text: &str) -> impl Iterator<Item = String> + '_ {
    text.split(|c: char| !c.is_alphanumeric())
        .map(str::to_lowercase)
        .filter(|w| w.len() >= 3 && !COMMON.contains(&w.as_str()))
        .map(|w| stem(&w))
}

/// The guide's sections: heading and text.
fn sections() -> Vec<(&'static str, &'static str)> {
    GUIDE
        .split("\n## ")
        .skip(1)
        .filter_map(|s| s.split_once('\n'))
        .map(|(head, body)| (head.trim(), body.trim()))
        .collect()
}

fn score(asked: &HashSet<String>, head: &str, body: &str) -> usize {
    let head: HashSet<String> = words(head).collect();
    let mut body_words: HashMap<String, usize> = HashMap::new();
    for w in words(body) {
        *body_words.entry(w).or_default() += 1;
    }
    asked
        .iter()
        .map(|w| {
            let in_head = if head.contains(w) { HEADING_WEIGHT } else { 0 };
            in_head + body_words.get(w).copied().unwrap_or(0).min(BODY_MAX)
        })
        .sum()
}

/// The best sections for a question, with their headings, or a line saying the guide has nothing.
pub fn answer(question: &str) -> String {
    let asked: HashSet<String> = words(question).collect();
    let mut found: Vec<(usize, &str, &str)> = sections()
        .into_iter()
        .map(|(h, b)| (score(&asked, h, b), h, b))
        .filter(|(n, _, _)| *n >= 2)
        .collect();
    // Stable: equal scores stay in the guide's order.
    found.sort_by_key(|f| std::cmp::Reverse(f.0));
    let Some(&(top, _, _)) = found.first() else {
        return NOTHING.into();
    };
    let mut out = String::new();
    for (n, head, body) in found.into_iter().take(SHOWN) {
        let piece = format!("## {head}\n{body}\n");
        // Further sections only when they match about as well and fit whole.
        if !out.is_empty() && (n * 2 < top || out.len() + piece.len() + 1 > CAP) {
            break;
        }
        if !out.is_empty() {
            out.push('\n');
        }
        out.push_str(&piece);
    }
    out.chars().take(CAP).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_about_the_wake_word_finds_the_voice_section() {
        let text = answer("How do I turn on the wake word?");
        assert!(text.starts_with("## The voice: Hey Jagnar"), "{text}");
        assert!(text.contains("Wake word"), "{text}");
        assert!(text.len() <= CAP);
    }

    #[test]
    fn a_question_about_running_a_plan_finds_the_plans_section() {
        let text = answer("how does running a plan work?");
        assert!(text.starts_with("## Plans: running a plan"), "{text}");
        assert!(text.contains("Run the plan"), "{text}");
    }

    #[test]
    fn nonsense_gets_the_nothing_line() {
        assert_eq!(answer("zorbly quuxing flimflam"), NOTHING);
        assert_eq!(answer("how do I"), NOTHING);
        assert_eq!(answer(""), NOTHING);
    }

    #[test]
    fn the_guide_is_split_in_sections_that_fit_and_names_no_maker_but_the_team() {
        let all = sections();
        assert!(all.len() > 15, "{}", all.len());
        for (head, body) in all {
            assert!(head.len() + body.len() + 5 <= CAP, "{head} is too long");
        }
        let low = GUIDE.to_lowercase();
        for word in [["clau", "de"].concat(), ["anthro", "pic"].concat()] {
            assert!(!low.contains(&word));
        }
    }
}
