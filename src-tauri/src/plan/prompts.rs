//! The request Jagnar prepares when the user asks the agent to write a task list Jagnar can read (ported from
//! `src/lib/plan/prompts.ts`).

/// Claude Code's current models, strongest first: what the installed Claude Code offers (its kept answer, see
/// `claude_models.rs`), else the built-in ids. No Jagnar update is needed for a new model.
pub fn claude_code_models() -> Vec<String> {
    crate::claude_models::family_ids()
}

/// The task-list request for a file, with the agent's models (strongest first) to choose from.
pub fn task_list_prompt(file: &str, models: &[&str]) -> String {
    [
        format!("Write a task list for this project in {file}, in this format so Jagnar can show and run it:"),
        String::new(),
        "## Section name".into(),
        String::new(),
        "- [ ] **1. Step title** (optional short note)".into(),
        "  - What the step does, one point per line.".into(),
        "  - Validate: how to check it is done.".into(),
        format!("  - Model: {}", models.get(1).copied().unwrap_or("model-id")),
        String::new(),
        format!(
            "For each step choose the model that fits the work ({}): the strongest for money, security and hard \
             design, a mid model for normal coding, the smallest for small edits and docs. If the file already exists, \
             keep what is there and add to it. Ask me first if the goal is not clear from the project's files.",
            models.join(", ")
        ),
        String::new(),
        "Keep each step to one feature or change touching at most 4 or 5 files, so one session finishes it in about 30 \
         to 40 tool calls; split bigger work into more steps (a session re-reads its whole conversation on every tool \
         call, so one long step costs far more than several short ones)."
            .into(),
        String::new(),
        "Goal: ".into(),
    ]
    .join("\n")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_the_file_and_shows_a_step_format() {
        let ids = claude_code_models();
        let refs: Vec<&str> = ids.iter().map(String::as_str).collect();
        let p = task_list_prompt("PLAN.md", &refs);
        assert!(p.contains("PLAN.md"));
        assert!(p.contains("  - Model: claude-opus-5-6"));
        // The example step is one Jagnar itself can read.
        let example = &p[p.find("## Section name").unwrap()..p.find("For each step").unwrap()];
        let step = &crate::plan::tasklist::parse_plan(example).steps[0];
        assert_eq!(step.number.as_deref(), Some("1"));
        assert_eq!(step.title, "Step title");
        assert_eq!(step.model.as_deref(), Some("claude-opus-5-6"));
        assert_eq!(step.details.len(), 2);
    }
}
