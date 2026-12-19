// Stage K (docs/PLAN-TASKS.md): skills and saved sign-ins on a master. Skills live in the user's memory (account
// memory, skills.rs); a lesson ("watch me", skill_watch.rs) runs where the screen is (through the screen helper when
// this master is in Windows' session 0); practice runs are screen jobs (V3) with the skill.

use super::{Master, b, s, to};
use crate::screen_loop::Thinker;
use crate::skills;
use serde_json::{Value, json};
use std::sync::Arc;

impl Master {
    pub(super) fn skills_cmd(&self, cmd: &str, args: &Value) -> Result<Value, String> {
        let db = &self.db;
        let id = s(args, "id");
        match cmd {
            "skills_list" => to(skills::list(db, b(args, "suggested"))),
            "skills_save" => {
                let saved = skills::save(db, &id, &s(args, "name"), &s(args, "steps"), false)?;
                // Saving a suggestion approves it: its "read and approve" note is done.
                self.written_note_done(&saved.id);
                to(Ok(saved))
            }
            "skills_remove" => {
                skills::remove(db, &id)?;
                self.written_note_done(&id);
                // Its off-screen browser profile (kept sign-ins) goes with it.
                crate::browser_hands::forget(&self.dir, &format!("skill-{id}"));
                to(Ok(()))
            }
            "skills_approve" => {
                let out = skills::approve(db, &id)?;
                self.written_note_done(&id);
                to(Ok(out))
            }
            "skills_allow" => {
                let allow: Vec<String> = args["allow"]
                    .as_array()
                    .map(|a| {
                        a.iter()
                            .filter_map(|v| v.as_str().map(str::to_string))
                            .collect()
                    })
                    .unwrap_or_default();
                to(skills::set_allow(db, &id, &allow))
            }
            "skills_proven" => to(skills::mark_proven(db, &id)),
            // What the voice model is told: one line per active skill.
            "skills_voice" => Ok(json!(skills::names_for_voice(db))),
            // A practice run: a screen job with the skill, while the owner watches (who reads the screen as voice_do).
            "skills_practice" => {
                let skill = skills::get(db, &id)?;
                if skill.status != "active" {
                    return Err("Approve the skill first, then practise it.".into());
                }
                let goal = {
                    let g = s(args, "goal");
                    if g.trim().is_empty() {
                        format!(
                            "Do the job of the skill \"{}\" once, as its steps say (a practice run while the user watches).",
                            skill.name
                        )
                    } else {
                        g
                    }
                };
                let thinker = self.thinker_of(args)?;
                self.screen_job(
                    &goal,
                    &s(args, "language"),
                    thinker,
                    Some(skill),
                    false,
                    Box::new(|_| {}),
                )
            }
            // K3: saved sign-ins (site and user name only come back; a password never does).
            "skills_logins" => Ok(json!(skills::logins())),
            "skills_login_set" => {
                let site =
                    skills::login_set(&s(args, "site"), &s(args, "user"), &s(args, "password"))?;
                Ok(json!({"site": site}))
            }
            "skills_login_remove" => to(skills::login_remove(&s(args, "site"))),
            // Voice hands step 6: saved cards (name, last four digits and expiry come back; never the number or code).
            "skills_cards" => Ok(json!(skills::cards())),
            "skills_card_set" => skills::card_set(
                &s(args, "id"),
                &s(args, "label"),
                &s(args, "holder"),
                &s(args, "number"),
                &s(args, "expiry"),
                &s(args, "cvc"),
            ),
            "skills_card_remove" => to(skills::card_remove(&s(args, "id"))),
            // K4: lessons.
            "skills_watch_start" => {
                let r = crate::skill_watch::start(Arc::new(crate::screen::run))?;
                self.voice
                    .tell(&json!({"ev": "lesson", "state": "watching", "lesson": r}));
                Ok(r)
            }
            "skills_watch_status" => Ok(crate::skill_watch::status()),
            "skills_watch_note" => Ok(json!({"taken": crate::skill_watch::note(&s(args, "text"))})),
            "skills_watch_cancel" => {
                let had = crate::skill_watch::stop().is_some();
                self.voice
                    .tell(&json!({"ev": "lesson", "state": "cancelled"}));
                Ok(json!({"cancelled": had}))
            }
            "skills_watch_stop" => {
                let thinker = self.thinker_of(args)?;
                let notes = crate::skill_watch::stop().ok_or("No lesson is going on.")?;
                let lines = notes.lines.len();
                let me = self.me.get().cloned().ok_or("The master is not ready.")?;
                let (language, hint) = (s(args, "language"), s(args, "name"));
                self.voice
                    .tell(&json!({"ev": "lesson", "state": "writing", "lines": lines}));
                std::thread::spawn(move || {
                    let Some(m) = me.upgrade() else { return };
                    m.write_lesson(notes, &language, &hint, &thinker);
                });
                Ok(json!({"writing": true, "lines": lines}))
            }
            _ => Err(format!("This master does not know the command {cmd}.")),
        }
    }

    /// Who reads the screen: as the window asked ("via"), else as Settings, Voice says (a terminal, a task).
    fn thinker_of(&self, args: &Value) -> Result<Thinker, String> {
        if args.get("via").is_some_and(|v| !v.is_null()) {
            Thinker::from_args(args)
        } else {
            Thinker::from_args(&self.screen_reader_args())
        }
    }

    /// Writes a finished lesson as a suggested skill, tells the windows and leaves a note in the Inbox.
    fn write_lesson(
        &self,
        notes: crate::skill_watch::Notes,
        language: &str,
        hint: &str,
        thinker: &Thinker,
    ) {
        let language = if language.trim().is_empty() {
            "English"
        } else {
            language.trim()
        };
        let result = if notes.lines.is_empty() {
            Err(
                "Nothing was noted in the lesson (no clicks, keys or changes were seen)."
                    .to_string(),
            )
        } else {
            let prompt = crate::skill_watch::writer_prompt(&notes, language, hint);
            thinker
                .think_with(
                    &self.dir,
                    crate::skill_watch::WRITER,
                    &prompt,
                    &notes.pictures,
                )
                .or_else(|_| {
                    thinker.think_with(
                        &self.dir,
                        crate::skill_watch::WRITER,
                        &prompt,
                        &notes.pictures,
                    )
                })
                .and_then(|raw| crate::skill_watch::read_written(&raw))
                .and_then(|(name, steps, summary)| {
                    // A name already taken gets a number.
                    let mut tried = name.clone();
                    for n in 2..20 {
                        match skills::save(&self.db, "", &tried, &steps, true) {
                            Ok(sk) => return Ok((sk, summary)),
                            Err(e) if e.contains("already") => tried = format!("{name} {n}"),
                            Err(e) => return Err(e),
                        }
                    }
                    Err("Too many skills with that name.".into())
                })
        };
        let (title, text, ev) = match &result {
            Ok((sk, summary)) => (
                format!("Jagnar wrote a skill from your lesson: {}", sk.name),
                format!(
                    "{}\n\nRead its steps, correct them if needed and approve it in Tasks, Skills; then practise it once.\n\n{}",
                    summary.trim(),
                    sk.steps
                ),
                json!({"ev": "lesson", "state": "written", "skill": sk, "say": format!("I wrote the skill \"{}\". Read it in Tasks, Skills, and approve it when it is right.", sk.name)}),
            ),
            Err(e) => (
                "A lesson could not be written as a skill".to_string(),
                e.clone(),
                json!({"ev": "lesson", "state": "failed", "say": format!("I could not write the skill: {e}")}),
            ),
        };
        let item = crate::inbox::NewItem {
            kind_of: if result.is_ok() { "info" } else { "problem" }.into(),
            kind: "skill".into(),
            title,
            text,
            key: result.as_ref().ok().map(|(sk, _)| written_key(&sk.id)),
            open: Some(json!({"label": "Open Skills", "view": "tasks", "tab": "skills"})),
            form: None,
            source: Some(json!({"kind": "skill"})),
        };
        if let Ok((added, new)) = crate::inbox::add_new(&self.db, &item) {
            self.inbox_teller()(&json!({"change": "add", "item": added, "new": new}));
        }
        self.voice.tell(&ev);
    }

    /// The Inbox note "Jagnar wrote a skill ... approve it" goes once that skill is approved, saved or deleted (it
    /// stayed open after both on the laptop, 0.1.79).
    fn written_note_done(&self, id: &str) {
        if !id.is_empty() && crate::inbox::resolve(&self.db, &written_key(id)).unwrap_or(false) {
            self.inbox_teller()(&json!({"change": "remove", "item": null}));
        }
    }
}

fn written_key(id: &str) -> String {
    format!("skill-written:{id}")
}
