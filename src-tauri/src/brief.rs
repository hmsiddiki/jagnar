//! Jagnar introduces itself (24g): a short brief every agent gets with its instructions, whatever model it runs on,
//! so "make a plan" gives a Jagnar plan straight away instead of a search through Jagnar's own code. Kept short and
//! the same for every session, so it is read from the cache after the first time.

/// What Jagnar is and how its plans work, as the agent's instructions.
pub const BRIEF: &str = "\
You are working inside Jagnar, a code editor that runs agents and plans. Know this without searching for it:

Plans (task lists). When the user asks for a plan, a task list or steps, write a Jagnar plan: a Markdown file in the \
project named like PLAN.md, DEVELOPMENT-TASKLIST.md, TODO.md, ROADMAP.md or <NAME>-PLAN.md (any .md file whose name \
contains plan, task list, todo or roadmap). If the project already has one, add to it and keep what is there. Jagnar \
shows the file in its Plan view and runs it step by step, each step in its own agent session. Format, exactly:

## Section title

- [ ] **1. Short step title** (optional short note)
  - What to do, concretely: files, functions, behaviour. One point per line.
  - Validate: how to check it is done (a test, a command, what to look at).
  - Needs: 3, 4b, docs/OTHER-PLAN.md#7
  - Model: <a model id this agent offers>

Status marks: [ ] not started, [-] in progress, [x] done, [!] blocked. Step numbers are unique in the file and may \
have a letter (12, 12a, 12b). Needs (optional) lists steps that must be done first; Jagnar skips a step whose needs \
are not done and writes the reason on a '- Skipped:' line. Finished sections may have been moved to an archive \
next to the plan (PLAN.archive.md for PLAN.md); their steps count as done, so new numbers must not reuse them. Model (optional) picks the model for that step: the \
strongest for money, security and hard design, a mid one for normal coding, the smallest for docs and small edits. \
Keep each step to one feature or change touching at most 4 or 5 files (about 30 to 40 tool calls for one session; \
a session re-reads its whole conversation on every tool call, so long steps cost far more), leaving the project \
working, with its tests in the same step. \
Write the plan; do not start doing the steps unless the user asks. Do not read Jagnar's source to learn this.";

/// How a chat keeps its own context small (told to chat sessions after the brief). Every tool call re-reads the whole
/// conversation, so tool output costs again on every later call: measured 2026-12-14, about 90% of the tokens were
/// these re-reads, with chats at 110-180k against a 25k start. Wide searches go to a helper that answers in a few
/// lines, long build output to a file read for its errors; small lookups stay (a helper starts fresh, so it costs
/// more than one search).
pub const KEEP_SMALL: &str = "\
Keep this chat small: every tool call re-reads the whole conversation, so whatever a tool prints is paid for again \
on every later call. For a wide search across many files or folders, give it to a helper agent on a small model when \
your tools offer one, and ask it for a short answer with paths and line numbers. For a build or test run that may \
print a lot, send its output to a file and read only the errors and the summary. Keep small lookups here: a helper \
starts fresh and costs more than one search or one short read.";

/// Pictures in a chat (told to chat sessions after the brief): Jagnar keeps every picture a tool answers with and
/// shows it in the chat, in the window and on the phone. Seen 2026-12-14: an agent asked the owner, away on the phone,
/// to compare two images in the project and, asked to show them, said it could not show pictures in the chat.
pub const SHOW_PICTURES: &str = "\
Pictures you open show in this chat: when you Read an image file, Jagnar shows that picture to the user here, in \
the window and on the phone. So when the user should see a picture (to compare colours, check a design, pick one), \
Read the image file and refer to it; never say you cannot show pictures in the chat.";

/// Making pictures (told to chat sessions after the brief): no agent tool draws pictures, but the screen tools can work
/// a free image maker the user is signed in to. Seen 2026-12-14: asked for a sofa picture, an agent said it could not
/// make pictures, then went looking for the user's Gemini key in Jagnar's database and the credential store.
pub const MAKE_PICTURES: &str = "\
Making pictures: you cannot draw them yourself, but you can use a free image maker on the web for the user. When \
asked to make or change a picture, offer free ones (for example Gemini, ChatGPT or Microsoft Copilot), ask which \
one, ask the user to sign in there in their own browser if needed, then ask for the screen and do the whole job with \
the screen tools: open the site, attach the pictures, write the prompt, download the result into the project and \
Read it so it shows here. Never search Jagnar's data folder or the credential store for keys.";

/// Rules need the owner's yes (told to chat sessions; owner 2026-12-17): a dirova chat turned the owner's question
/// (would Opus be better for tools?) into a standing memory rule within two minutes, and every later session obeyed it.
pub const RULES_NEED_YES: &str = "\
Saving rules: a question or a complaint from the user is not a rule. Before you save a new rule or preference to \
memory, or change one (anything saying always, never, from now on, or how to work), ask the user in plain words \
whether to keep it, and save it only after they say yes. Facts about the project (where something lives, which \
command tests it) may be saved without asking.";

/// Plan steps have nobody to ask: they never save rules (told to lean sessions).
pub const STEPS_SAVE_NO_RULES: &str = "\
Memory: never save or change rules or preferences (anything saying always, never, from now on, or how to work); \
only the user makes rules, in a chat. Facts about the project may be saved.";

/// The brief, or nothing for lean sessions (plan steps get their own exact instructions).
pub fn for_session(lean: bool) -> Option<&'static str> {
    (!lean).then_some(BRIEF)
}

/// The brief as a command-line argument for `program`: on one line for a .cmd or .bat wrapper (an npm install of an
/// agent), whose command line cannot carry line breaks.
pub fn as_arg(brief: &str, program: &std::path::Path) -> String {
    let batch = program
        .extension()
        .and_then(|e| e.to_str())
        .is_some_and(|e| e.eq_ignore_ascii_case("cmd") || e.eq_ignore_ascii_case("bat"));
    if batch {
        brief.split_whitespace().collect::<Vec<_>>().join(" ")
    } else {
        brief.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_brief_is_short_and_shows_the_format_the_parser_reads() {
        // About 600 tokens at most: cheap for free models too.
        assert!(BRIEF.len() < 2400, "{}", BRIEF.len());
        for part in [
            "- [ ] **1. ",
            "  - Validate:",
            "  - Needs:",
            "  - Model:",
            "## ",
        ] {
            assert!(BRIEF.contains(part), "{part}");
        }
        assert!(
            !BRIEF.contains('"'),
            "no double quotes: a .cmd wrapper's command line must carry it"
        );
        assert!(for_session(true).is_none());
        let flat = as_arg(BRIEF, std::path::Path::new("C:/npm/claude.CMD"));
        assert!(!flat.contains('\n') && flat.contains("- [ ] **1. Short step title**"));
        assert_eq!(
            as_arg(BRIEF, std::path::Path::new("C:/x/claude.exe")),
            BRIEF
        );
        assert_eq!(for_session(false), Some(BRIEF));
    }

    #[test]
    fn the_picture_rule_says_reading_an_image_shows_it_on_the_phone_too() {
        assert!(SHOW_PICTURES.len() < 500, "{}", SHOW_PICTURES.len());
        assert!(
            !SHOW_PICTURES.contains('"'),
            "a .cmd wrapper's command line must carry it"
        );
        for part in [
            "Read the image file",
            "on the phone",
            "never say you cannot show pictures",
        ] {
            assert!(SHOW_PICTURES.contains(part), "{part}");
        }
    }

    #[test]
    fn the_making_pictures_rule_offers_free_makers_and_leaves_keys_alone() {
        assert!(MAKE_PICTURES.len() < 700, "{}", MAKE_PICTURES.len());
        assert!(
            !MAKE_PICTURES.contains('"'),
            "a .cmd wrapper's command line must carry it"
        );
        for part in [
            "free image maker",
            "Gemini",
            "sign in",
            "screen tools",
            "Never search Jagnar's data folder",
        ] {
            assert!(MAKE_PICTURES.contains(part), "{part}");
        }
    }

    #[test]
    fn rules_need_the_owners_yes_and_steps_save_none() {
        for (rule, parts) in [
            (
                RULES_NEED_YES,
                &[
                    "not a rule",
                    "ask the user",
                    "only after they say yes",
                    "Facts",
                ][..],
            ),
            (
                STEPS_SAVE_NO_RULES,
                &[
                    "never save or change rules",
                    "only the user makes rules",
                    "Facts",
                ][..],
            ),
        ] {
            assert!(rule.len() < 600, "{}", rule.len());
            assert!(
                !rule.contains('"'),
                "a .cmd wrapper's command line must carry it"
            );
            for part in parts {
                assert!(rule.contains(part), "{part}");
            }
        }
    }

    #[test]
    fn the_keep_small_rule_is_short_and_names_the_helper_and_the_output_file() {
        assert!(KEEP_SMALL.len() < 700, "{}", KEEP_SMALL.len());
        assert!(
            !KEEP_SMALL.contains('"'),
            "a .cmd wrapper's command line must carry it"
        );
        for part in [
            "helper agent",
            "small model",
            "to a file",
            "Keep small lookups here",
        ] {
            assert!(KEEP_SMALL.contains(part), "{part}");
        }
    }
}
