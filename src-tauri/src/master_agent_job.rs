// An agent job (T3, rebuilt on the owner's decision of 2026-12-04): the working agent is started directly with the
// request in words and works alone. No plan file and no plan runner: the runner is another component, which a task
// runs as a plan job. The agent works in the task's project when it names one, else in the task's own folder in
// Jagnar's data, so no project is needed. The unattended safety is the plan run's own (run_rules: allowed commands,
// writable folders, the never-lists), plus the job's budget and the owner's stop. A question only the owner can
// answer goes to the Inbox; the answer carries the same session on. The agent's final answer is the job's report.

use super::Master;
use crate::plan::env::{Flow, RunEnv, TurnRequest};
use crate::tasks::{self, Job, Task};
use serde_json::{Value, json};
use std::sync::Arc;

/// The line an agent ends its answer with when it cannot go on without the owner.
pub const NEEDS_YOU: &str = "NEEDS YOU:";

/// An agent job carried on after the owner answered its Inbox question: the job's place in the task, its session
/// and the answer.
#[derive(Clone, Debug, PartialEq)]
pub struct Resume {
    pub job: usize,
    pub session_id: String,
    pub answer: String,
}

/// What the agent is told at the start of a job. `place`: where it works, one sentence.
pub fn job_prompt(title: &str, prompt: &str, place: &str) -> String {
    format!(
        "This is the task \"{title}\". It runs by itself on this machine and nobody is watching. {place}\n\n\
         Do this:\n{prompt}\n\n\
         Work alone to the end. What the run rules do not allow is refused: find another way, or leave that part and \
         say so. When the work is done, answer with what you did and what you found, short and plain: that answer is \
         the task's report. If you truly cannot go on without the owner (a missing login, a choice only they can \
         make), end your answer with one line that starts \"{NEEDS_YOU}\" followed by the question, written so it \
         can be answered without reading anything else. The owner answers it in the Inbox and you go on from there."
    )
}

/// What the agent is told when the owner answered its question.
pub fn answer_prompt(answer: &str) -> String {
    format!(
        "The owner answered your question:\n{}\n\nGo on with the task from where you stopped, with the same rules. \
         When it is done, answer with what you did and found; if you still cannot go on, end with a new \
         \"{NEEDS_YOU}\" line.",
        answer.trim()
    )
}

/// The question in an answer that ends with a "NEEDS YOU:" line (markdown marks around it allowed).
pub fn needs_you(answer: &str) -> Option<String> {
    let lines: Vec<&str> = answer.lines().collect();
    let at = lines.iter().rposition(|l| {
        l.trim()
            .trim_start_matches(['*', '_', '#', '>', '-', ' '])
            .to_uppercase()
            .starts_with(NEEDS_YOU)
    })?;
    let first = lines[at]
        .trim()
        .trim_start_matches(['*', '_', '#', '>', '-', ' ']);
    let mut q = first[NEEDS_YOU.len()..]
        .trim_start_matches(['*', '_'])
        .trim()
        .to_string();
    for l in &lines[at + 1..] {
        q.push('\n');
        q.push_str(l);
    }
    let q = q.trim().trim_end_matches(['*', '_']).trim().to_string();
    (!q.is_empty()).then_some(q)
}

/// The Inbox question an agent job asks: answered in words, or left.
pub fn question_item(
    t: &Task,
    job: usize,
    session_id: &str,
    question: &str,
) -> crate::inbox::NewItem {
    crate::inbox::NewItem {
        kind_of: "answer".into(),
        kind: "task-question".into(),
        title: format!("{}: needs you", t.title),
        text: question.chars().take(3000).collect(),
        key: Some(format!("task-question:{}", t.id)),
        open: Some(json!({"label": "Open Tasks", "view": "tasks"})),
        form: Some(json!({
            "choices": [{"id": "leave", "label": "Leave it"}],
            "text": "Your answer (the work goes on with it)",
        })),
        source: Some(json!({
            "kind": "task-question",
            "taskId": t.id,
            "job": job,
            "sessionId": session_id,
        })),
    }
}

/// The resume an Inbox answer asks for; None when the owner left the question.
pub fn resume_of(source: &Value, answer: &Value) -> Option<Resume> {
    let text = answer["text"].as_str().unwrap_or("").trim();
    if text.is_empty() || answer["choice"] == "leave" {
        return None;
    }
    Some(Resume {
        job: usize::try_from(source["job"].as_u64()?).ok()?,
        session_id: source["sessionId"]
            .as_str()
            .filter(|s| !s.is_empty())?
            .to_string(),
        answer: text.to_string(),
    })
}

/// Whether a plan file Jagnar once wrote for an agent job (`.jagnar/tasks/<id>.md`, before 2026-12-04).
fn old_task_plan(text: &str) -> bool {
    text.starts_with("# Task:") && text.contains("Written by Jagnar for this task")
}

impl Master {
    /// The resume waiting for this task's next run, when it is still for an agent job of the task.
    pub(super) fn take_resume(&self, t: &Task) -> Option<Resume> {
        let r = self
            .agent_resumes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(&t.id)?;
        matches!(t.jobs.get(r.job), Some(Job::Agent { .. })).then_some(r)
    }

    /// T3: agent work said in words, done by the working agent directly (see the top of this file).
    pub(super) fn task_agent(
        &self,
        t: &Task,
        job: usize,
        project_id: &str,
        prompt: &str,
        budget: Option<f64>,
        resume: Option<Resume>,
    ) -> Result<(bool, String), String> {
        let (project, place) = if project_id.is_empty() {
            let own = self.dir.join("tasks").join(&t.id);
            std::fs::create_dir_all(&own).map_err(|e| format!("{}: {e}", own.display()))?;
            let mut p = crate::projects::tasks_project(&self.db, &self.dir.join("tasks"))?;
            p.path = crate::projects::display_path(&own);
            let place = format!(
                "You work in this task's own folder, {}; keep anything you make there.",
                p.path
            );
            (p, place)
        } else {
            let p = crate::projects::get(&self.db, project_id)
                .map_err(|_| "Its project is not on this machine any more.".to_string())?;
            let place = format!("You work in the project {} ({}).", p.name, p.path);
            (p, place)
        };
        let mut env = self.run_env(&project.id)?;
        env.project = project.clone();

        // The agent, models and mode of the last plan run here (any project's when this one never ran one), with the
        // agent's address as Settings has it now.
        let kept = super::cli_plan::kept_start(&self.dir, &project.id)?;
        let settings =
            serde_json::to_value(crate::settings::get_all(&self.db)?).map_err(|e| e.to_string())?;
        let start = super::cli_plan::with_current_agent(kept, &settings);
        let setup = super::plan_runs::start_of(&json!({ "start": start }))?.setup();
        let turns = setup.turns;
        let wanted = setup
            .options
            .model
            .clone()
            .filter(|m| !m.trim().is_empty())
            .unwrap_or(setup.default_model.clone());
        if wanted.trim().is_empty() {
            return Err(
                "No model is set for the agent: start one plan run from a Jagnar window once."
                    .into(),
            );
        }
        let (agent, model) = turns.route(&wanted);
        let mode = if setup.options.mode.is_empty() {
            "auto".to_string()
        } else {
            setup.options.mode.clone()
        };
        let (session_id, text, context) = match &resume {
            Some(r) => (Some(r.session_id.clone()), answer_prompt(&r.answer), None),
            None => (
                None,
                job_prompt(&t.title, prompt, &place),
                crate::plan::env::memory_context(&env, turns.memory, prompt),
            ),
        };
        let req = TurnRequest {
            session_id,
            prompt: text,
            model,
            mode,
            setup: turns.setups.get(&agent).cloned(),
            agent,
            base_url: turns.base_url.clone(),
            effort: turns.effort.clone(),
            lean: turns.lean,
            index_tools: turns.index_tools,
            browser_tools: turns.browser_tools,
            context,
            title: Some(format!("Task: {}", t.title)),
            ruled: true,
            plan_rules: None,
            mcp_servers: Vec::new(),
        };

        // The budget is this run's: what the session cost before it (an answered question's earlier turns) is not
        // counted.
        let budget = budget.filter(|b| *b > 0.0);
        let mut base: Option<f64> = None;
        let mut spent = 0.0;
        let (mut stopped, mut over) = (false, false);
        let end = env.agent_turn(&req, &mut |e| {
            if let Some(crate::agent::AgentEvent::Session { session }) = e {
                let b = *base.get_or_insert(session.cost_usd);
                spent = session.cost_usd - b;
            }
            if self.task_stopped(&t.id) {
                stopped = true;
                return Flow::Stop;
            }
            if budget.is_some_and(|b| spent >= b) {
                over = true;
                return Flow::Stop;
            }
            Flow::Go
        })?;
        let refused = env.agent_refused(&end.session_id);
        let refused_note = if refused.is_empty() {
            String::new()
        } else {
            format!(
                "\nRefused by the run rules: {}.",
                crate::run_rules::refused_reason(&refused)
            )
        };
        let said = end.result.clone().unwrap_or_default();
        if stopped {
            return Ok((false, "Stopped by you.".into()));
        }
        if over {
            return Ok((
                false,
                format!(
                    "Stopped at its budget of ${:.2} (${spent:.2} spent).{refused_note}",
                    budget.unwrap_or(0.0)
                ),
            ));
        }
        if end.status == "idle"
            && !end.is_error
            && let Some(q) = needs_you(&said)
        {
            let item = question_item(t, job, &end.session_id, &q);
            if let Ok((added, new)) = crate::inbox::add_new(&self.db, &item) {
                self.inbox_teller()(&json!({"change": "add", "item": added, "new": new}));
            }
            return Ok((
                false,
                format!(
                    "Waiting for you: {q}\n(Asked in the Inbox; your answer there carries the work on.){refused_note}"
                ),
            ));
        }
        if end.status == "idle" && !end.is_error && !said.trim().is_empty() {
            return Ok((true, format!("{}{refused_note}", said.trim())));
        }
        let why = if said.trim().is_empty() {
            format!("The agent ended without an answer ({}).", end.status)
        } else {
            said.trim().to_string()
        };
        Ok((false, format!("{why}{refused_note}")))
    }

    /// The owner's answer to an agent job's question: the task runs again from that job, in the same session, with
    /// the answer. True when the item was such a question.
    pub(super) fn agent_job_answered(&self, item: &crate::inbox::InboxItem) -> bool {
        let Some(src) = item
            .source
            .as_ref()
            .filter(|s| s["kind"] == "task-question")
        else {
            return false;
        };
        let answer = item.answer.clone().unwrap_or(Value::Null);
        let (Some(resume), Some(id)) = (resume_of(src, &answer), src["taskId"].as_str()) else {
            return true;
        };
        let Ok(Some(t)) = tasks::get(&self.db, id) else {
            return true;
        };
        let Some(me) = self.me.get().and_then(std::sync::Weak::upgrade) else {
            return true;
        };
        // Still running from before: the waiting answer is taken by its next run.
        self.agent_resumes
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(t.id.clone(), resume);
        Arc::clone(&me).task_run(t, false, "answer");
        true
    }

    /// Once per data folder: the one-step plans agent jobs used to write into projects (`.jagnar/tasks/<id>.md`) are
    /// removed, and the folder when nothing else is in it.
    pub(super) fn remove_old_task_plans(&self) {
        let mark = self.dir.join("tasks").join(".old-task-plans-removed");
        if mark.exists() {
            return;
        }
        for p in crate::projects::list(&self.db).unwrap_or_default() {
            let dir = std::path::Path::new(&p.path).join(".jagnar").join("tasks");
            let Ok(entries) = std::fs::read_dir(&dir) else {
                continue;
            };
            for e in entries.flatten() {
                let f = e.path();
                if f.extension().is_some_and(|x| x == "md")
                    && std::fs::read_to_string(&f).is_ok_and(|t| old_task_plan(&t))
                {
                    let _ = std::fs::remove_file(&f);
                }
            }
            let _ = std::fs::remove_dir(&dir);
        }
        if let Some(d) = mark.parent() {
            let _ = std::fs::create_dir_all(d);
        }
        let _ = std::fs::write(&mark, "");
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_question_is_read_from_the_last_needs_you_line() {
        assert_eq!(needs_you("Done: 3 files tidied."), None);
        assert_eq!(
            needs_you("I looked.\n\n**NEEDS YOU:** Which mailbox should I read, work or home?")
                .as_deref(),
            Some("Which mailbox should I read, work or home?")
        );
        assert_eq!(
            needs_you("needs you: the site asks for a code\nsent to your phone.").as_deref(),
            Some("the site asks for a code\nsent to your phone.")
        );
        assert_eq!(needs_you("NEEDS YOU:   "), None);
    }

    #[test]
    fn an_answer_resumes_and_leave_does_not() {
        let src = json!({"kind": "task-question", "taskId": "t1", "job": 1, "sessionId": "s9"});
        assert_eq!(
            resume_of(&src, &json!({"text": " the work one "})),
            Some(Resume {
                job: 1,
                session_id: "s9".into(),
                answer: "the work one".into()
            })
        );
        assert_eq!(resume_of(&src, &json!({"choice": "leave"})), None);
        assert_eq!(
            resume_of(&src, &json!({"text": "x", "choice": "leave"})),
            None
        );
        assert_eq!(resume_of(&json!({"job": 1}), &json!({"text": "x"})), None);
    }

    #[test]
    fn the_prompt_says_where_and_how_to_ask() {
        let p = job_prompt(
            "Weekly tidy",
            "Delete old logs.",
            "You work in the project site (/srv/site).",
        );
        assert!(
            p.contains("\"Weekly tidy\"")
                && p.contains("Delete old logs.")
                && p.contains("/srv/site")
        );
        assert!(p.contains(NEEDS_YOU));
        assert!(
            answer_prompt(" the work one ").contains("answered your question:\nthe work one\n")
        );
    }

    #[test]
    fn only_jagnars_old_task_plans_are_removed() {
        assert!(old_task_plan(
            "# Task: Tidy\n\nWritten by Jagnar for this task and written again before each run; change the task, not this file.\n"
        ));
        assert!(!old_task_plan("# Task: my own notes\n"));
    }
}
