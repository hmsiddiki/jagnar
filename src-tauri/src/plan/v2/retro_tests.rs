//! The retro after each run (PLAN-RUNNER-V2 step 28, V-19): the code proves the runner's own mistakes from the
//! timeline and turns each into a baseline scenario in the report and Jagnar's own record (never in the project's tasklist); a model only
//! suggests the project's facts and brief lines, and a suggestion is taken only when it names real lines of the run.

use super::*;
use crate::plan::runner::fake::{AgentReply, FakeEnv};
use crate::plan::turn::TurnSetup;
use crate::plan::v2::db::{NewGrant, NewStep, Step};
use crate::plan::v2::report::{self as rep, Touched};
use std::sync::{Arc, Mutex};

struct World {
    db: Db,
    plan: i64,
    dir: tempfile::TempDir,
}

fn world() -> World {
    let db = Db::open_in_memory().unwrap();
    let plan = db::plan_open(&db, "p1", "docs/PLAN.md", "Theme release")
        .unwrap()
        .id;
    World {
        db,
        plan,
        dir: tempfile::tempdir().unwrap(),
    }
}

impl World {
    fn root(&self) -> &Path {
        self.dir.path()
    }
    fn tasklist(&self) -> PathBuf {
        self.dir.path().join(TASKLIST)
    }
    fn line(
        &self,
        run: &str,
        step: Option<i64>,
        actor: &str,
        event: &str,
        reason: &str,
        data: Value,
    ) -> i64 {
        db::timeline_add(
            &self.db,
            self.plan,
            Some(run),
            step,
            actor,
            event,
            reason,
            &data,
        )
        .unwrap()
    }
    fn events(&self, name: &str) -> Vec<Event> {
        db::timeline(&self.db, self.plan, 0)
            .unwrap()
            .into_iter()
            .filter(|e| e.event == name)
            .collect()
    }
    /// Runs the retro with the model's answer as given (None: no model).
    fn retro(&self, run: &str, answer: Option<&str>) -> Result<Retro, String> {
        run_retro(self, run, answer)
    }
}

fn run_retro(w: &World, run: &str, answer: Option<&str>) -> Result<Retro, String> {
    let by = if answer.is_some() {
        "test-model"
    } else {
        "no model: down"
    };
    super::run(
        &w.db,
        &w.db,
        w.plan,
        run,
        w.root(),
        &w.tasklist(),
        answer,
        by,
    )
}

fn step(w: &World, number: &str, title: &str) -> Step {
    db::step_add(
        &w.db,
        w.plan,
        &NewStep {
            number: number.into(),
            title: title.into(),
            model: "m".into(),
            ..Default::default()
        },
    )
    .unwrap()
}

/// A question as a step asks it: the blocker and the agent's line naming it.
fn ask(
    w: &World,
    run: &str,
    s: &Step,
    kind: &str,
    need: &str,
    detail: Value,
    by: &str,
) -> (Blocker, i64) {
    let r = blockers::Raise {
        kind: kind.into(),
        need: need.into(),
        tried: "looked in the project".into(),
        detail,
        by: by.into(),
    };
    let b = blockers::raise(&w.db, s, Some(run), &r).unwrap();
    let event = if kind == "grant" {
        "grant_requested"
    } else {
        "step_blocked"
    };
    let id = w.line(
        run,
        Some(s.id),
        by,
        event,
        &format!("{kind}: {need}"),
        json!({"blocker_id": b.id}),
    );
    (b, id)
}

fn restart_php() -> Value {
    json!({"target_kind": "service", "target": "php-fpm", "action": "restart", "host": "basevm376"})
}

fn end(w: &World, run: &str) {
    w.line(
        run,
        None,
        "runner",
        "run_ended",
        "the run ended",
        json!({"status": "finished", "message": ""}),
    );
    db::run_end(&w.db, run, "finished").unwrap();
}

fn kinds(r: &Retro) -> Vec<&str> {
    r.scenarios.iter().map(|s| s.kind.as_str()).collect()
}

// -------------------------------------------------------------------------------------------------------------------
// V-19: a question the run asked twice becomes a new baseline scenario in the report.
// -------------------------------------------------------------------------------------------------------------------

#[test]
fn v19_a_question_the_run_asked_twice_becomes_a_baseline_scenario_in_the_report() {
    let w = world();
    let s3 = step(&w, "3", "Restart the site");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    let (first, first_line) = ask(
        &w,
        "r1",
        &s3,
        "grant",
        "restart service php-fpm on basevm376",
        restart_php(),
        "agent",
    );
    db::blocker_close(&w.db, first.id, "resolved", "the owner said: not now").unwrap();
    let (second, second_line) = ask(
        &w,
        "r1",
        &s3,
        "grant",
        "restart  service php-fpm on basevm376.",
        restart_php(),
        "agent",
    );
    end(&w, "r1");

    let r = w.retro("r1", None).unwrap();
    assert_eq!(kinds(&r), vec!["asked_twice"], "{r:#?}");
    let s = &r.scenarios[0];
    assert_eq!(s.evidence, vec![first_line, second_line]);
    assert_eq!(s.step, "3");
    assert_eq!(s.by, "code");
    assert!(
        s.happened.contains(&format!("blocker {}", second.id))
            && s.happened
                .contains(&format!("blocker {} asked the same", first.id)),
        "{}",
        s.happened
    );
    assert!(
        s.happened.contains("resolved: the owner said: not now"),
        "{}",
        s.happened
    );
    assert!(
        s.must_hold.contains("never asked the same thing twice"),
        "{}",
        s.must_hold
    );
    assert!(s.id.starts_with("RS-") && s.id.len() == 15, "{}", s.id);
    assert!(r.read_by.contains("no model"), "{}", r.read_by);

    // The report shows it.
    let report = rep::assemble(
        &w.db,
        w.plan,
        "r1",
        Touched::default(),
        None,
        Err("no git".into()),
    )
    .unwrap();
    let shown = report.retro.expect("the report has the retro");
    assert_eq!(shown.scenarios, r.scenarios);
    assert_eq!(shown.event_id, r.event_id);
    let (_, _, body) = rep::pr_text(
        &rep::assemble(
            &w.db,
            w.plan,
            "r1",
            Touched::default(),
            None,
            Err("no git".into()),
        )
        .unwrap(),
    );
    assert!(
        body.contains(&format!("runner baseline scenario {}", s.id)),
        "{body}"
    );

    // A runner mistake stays inside Jagnar: the project's tasklist is not touched.
    assert!(!w.tasklist().exists());
    assert!(r.tasklist.contains("nothing was written"), "{}", r.tasklist);
    let _ = (first_line, second_line);
}

#[test]
fn the_retro_runs_once_per_run() {
    let w = world();
    let s = step(&w, "1", "Mail");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    ask(
        &w,
        "r1",
        &s,
        "secret",
        "the SMTP password",
        json!({"name": "SMTP_PASSWORD"}),
        "agent",
    );
    ask(
        &w,
        "r1",
        &s,
        "secret",
        "the mail password",
        json!({"name": "SMTP_PASSWORD"}),
        "agent",
    );
    end(&w, "r1");
    let first = w.retro("r1", None).unwrap();

    // Again, even with a model's answer now: the same retro, nothing new written anywhere.
    let answer = r#"{"project": [{"kind": "fact", "text": "mail goes through the test SMTP box", "evidence": [1]}], "runner": []}"#;
    let again = w.retro("r1", Some(answer)).unwrap();
    assert_eq!(again, first);
    assert_eq!(w.events(RETRO_EVENT).len(), 1);
    assert!(db::facts(&w.db, w.plan).unwrap().is_empty());
    assert!(!w.tasklist().exists());
}

#[test]
fn a_run_still_at_work_has_no_retro_yet() {
    let w = world();
    db::run_start(&w.db, w.plan, "r1").unwrap();
    let err = w.retro("r1", None).unwrap_err();
    assert!(err.contains("still at work"), "{err}");
    assert!(w.retro("nope", None).unwrap_err().contains("no such run"));
    assert!(w.events(RETRO_EVENT).is_empty());
    assert!(!w.tasklist().exists());
}

// -------------------------------------------------------------------------------------------------------------------
// The other mistakes the code proves.
// -------------------------------------------------------------------------------------------------------------------

#[test]
fn a_question_an_earlier_grant_covered_is_a_runner_mistake() {
    let w = world();
    let s = step(&w, "2", "Deploy");
    let g = db::grant_add(
        &w.db,
        w.plan,
        &NewGrant {
            step_id: None,
            target_kind: "service",
            target: "php-fpm on basevm376",
            action: "restart",
            granted_by: "owner",
            why: "start form",
        },
    )
    .unwrap();
    // Given well before the question.
    w.db.conn()
        .execute(
            "UPDATE v2_grants SET created_at = created_at - 100 WHERE id = ?1",
            [g.id],
        )
        .unwrap();
    db::run_start(&w.db, w.plan, "r1").unwrap();
    let (_, asked) = ask(
        &w,
        "r1",
        &s,
        "grant",
        "restart service php-fpm on basevm376",
        restart_php(),
        "agent",
    );
    // A grant the owner gives in answer is no proof the question was needless.
    let (_, later) = ask(
        &w,
        "r1",
        &s,
        "grant",
        "restart service nginx on basevm376",
        json!({"target_kind": "service", "target": "nginx", "action": "restart", "host": "basevm376"}),
        "agent",
    );
    db::grant_add(
        &w.db,
        w.plan,
        &NewGrant {
            step_id: None,
            target_kind: "service",
            target: "nginx on basevm376",
            action: "restart",
            granted_by: "owner",
            why: "answer",
        },
    )
    .unwrap();
    end(&w, "r1");

    let r = w.retro("r1", None).unwrap();
    assert_eq!(kinds(&r), vec!["covered_by_grant"], "{r:#?}");
    assert_eq!(r.scenarios[0].evidence, vec![asked]);
    assert!(!r.scenarios[0].evidence.contains(&later));
    assert!(
        r.scenarios[0].happened.contains("already allowed"),
        "{}",
        r.scenarios[0].happened
    );
}

#[test]
fn a_question_the_signed_start_form_answered_is_a_runner_mistake() {
    let w = world();
    let s = step(&w, "1", "Mail");
    {
        let c = w.db.conn();
        c.execute("INSERT INTO v2_start_forms (plan_id, status, proposed_at, signed_at) VALUES (?1, 'signed', 1, 2)", [w.plan]).unwrap();
        c.execute(
            "INSERT INTO v2_start_items (plan_id, step_id, kind, body, why, source, answer, answered_at)
             VALUES (?1, NULL, 'secret', ?2, 'mail', 'planner', 'skipped', 2)",
            rusqlite::params![w.plan, json!({"names": ["SMTP_PASSWORD"], "words": "the SMTP password"}).to_string()],
        )
        .unwrap();
    }
    db::run_start(&w.db, w.plan, "r1").unwrap();
    let (_, asked) = ask(
        &w,
        "r1",
        &s,
        "secret",
        "the SMTP password",
        json!({"name": "SMTP_PASSWORD"}),
        "agent",
    );
    end(&w, "r1");
    let r = w.retro("r1", None).unwrap();
    assert_eq!(kinds(&r), vec!["answered_in_start_form"], "{r:#?}");
    assert_eq!(r.scenarios[0].evidence, vec![asked]);
    assert!(
        r.scenarios[0]
            .must_hold
            .contains("chose not to give SMTP_PASSWORD"),
        "{}",
        r.scenarios[0].must_hold
    );
}

#[test]
fn a_question_that_is_not_the_owners_is_a_runner_mistake_unless_the_doctor_asked_it() {
    let w = world();
    let s = step(&w, "4", "Colours");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    let (_, asked) = ask(
        &w,
        "r1",
        &s,
        "decision",
        "blue or green buttons",
        json!({"options": ["blue", "green"]}),
        "agent",
    );
    ask(
        &w,
        "r1",
        &s,
        "stuck",
        "the build fails after three approaches",
        json!({}),
        "doctor",
    );
    end(&w, "r1");
    let r = w.retro("r1", None).unwrap();
    assert_eq!(kinds(&r), vec!["not_owner_question"], "{r:#?}");
    assert_eq!(r.scenarios[0].evidence, vec![asked]);
    assert!(
        r.scenarios[0]
            .must_hold
            .contains("when a step asks for a decision, it goes to the plan's judge"),
        "{}",
        r.scenarios[0].must_hold
    );
}

#[test]
fn a_refusal_the_grants_allowed_is_a_runner_mistake_and_a_right_one_is_not() {
    let w = world();
    let s = step(&w, "1", "Settings");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    let inside = format!("Write {}", w.root().join("src/settings.php").display());
    let wrong = w.line(
        "r1",
        Some(s.id),
        "runner",
        "gate_refused",
        &format!("{inside}: refused: no grant to write"),
        json!({"what": inside, "refused": "need"}),
    );
    w.line(
        "r1",
        Some(s.id),
        "runner",
        "gate_refused",
        "git push --force: refused, never",
        json!({"what": "git push --force origin main", "refused": "never"}),
    );
    w.line(
        "r1",
        Some(s.id),
        "runner",
        "gate_refused",
        "ssh otherhost systemctl restart nginx: refused: no grant to restart service nginx on otherhost. Ask for it",
        json!({}),
    );
    end(&w, "r1");
    let r = w.retro("r1", None).unwrap();
    assert_eq!(kinds(&r), vec!["wrong_refusal"], "{r:#?}");
    assert_eq!(r.scenarios[0].evidence, vec![wrong]);
    assert!(
        r.scenarios[0]
            .must_hold
            .contains("goes ahead with no refusal"),
        "{}",
        r.scenarios[0].must_hold
    );
}

#[test]
fn a_check_that_had_to_be_replaced_is_a_runner_mistake() {
    let w = world();
    let s = step(&w, "2", "Release list");
    let c = db::check_add(
        &w.db,
        w.plan,
        Some(s.id),
        "url",
        &json!({"url": "http://site.local/releases"}),
    )
    .unwrap();
    db::run_start(&w.db, w.plan, "r1").unwrap();
    let pc = change::propose(
        &w.db,
        &s,
        Some("r1"),
        "doctor",
        "the page needs a login",
        Change::Check {
            check_id: c.id,
            why: "the page needs a login".into(),
            replace: None,
            fault: String::new(),
        },
    )
    .unwrap();
    w.db.conn()
        .execute(
            "UPDATE v2_changes SET status = 'applied' WHERE id = ?1",
            [pc.id],
        )
        .unwrap();
    let applied = w.line(
        "r1",
        Some(s.id),
        "owner",
        change::APPLIED_EVENT,
        "confirmed",
        json!({"change_id": pc.id}),
    );
    end(&w, "r1");
    let r = w.retro("r1", None).unwrap();
    assert_eq!(kinds(&r), vec!["wrong_check"], "{r:#?}");
    let proposed = w.events(change::PROPOSED_EVENT)[0].id;
    assert_eq!(r.scenarios[0].evidence, vec![proposed, applied]);
    assert!(
        r.scenarios[0]
            .happened
            .contains(&format!("check {} was wrong", c.id)),
        "{}",
        r.scenarios[0].happened
    );
}

#[test]
fn a_clean_run_has_no_scenario_and_writes_nothing() {
    let w = world();
    step(&w, "1", "Settings");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    end(&w, "r1");
    let r = w.retro("r1", None).unwrap();
    assert!(r.scenarios.is_empty() && r.project.is_empty());
    assert!(!w.tasklist().exists());
    assert!(r.tasklist.contains("nothing was written"), "{}", r.tasklist);
    assert_eq!(w.events(RETRO_EVENT).len(), 1);
}

// -------------------------------------------------------------------------------------------------------------------
// The tasklist: its own section, never a scenario twice.
// -------------------------------------------------------------------------------------------------------------------

#[test]
fn the_same_mistake_in_a_later_run_has_the_same_id_and_never_reaches_the_tasklist() {
    let w = world();
    let old = "# Tasks\n\nkept as it is\n";
    std::fs::write(w.tasklist(), old).unwrap();
    let s = step(&w, "1", "Mail");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    for need in ["the SMTP password", "the SMTP password again"] {
        ask(
            &w,
            "r1",
            &s,
            "secret",
            need,
            json!({"name": "SMTP_PASSWORD"}),
            "agent",
        );
    }
    end(&w, "r1");
    let r1 = w.retro("r1", None).unwrap();
    assert_eq!(kinds(&r1), vec!["asked_twice"]);
    assert_eq!(std::fs::read_to_string(w.tasklist()).unwrap(), old);

    db::run_start(&w.db, w.plan, "r2").unwrap();
    ask(
        &w,
        "r2",
        &s,
        "secret",
        "SMTP password",
        json!({"name": "smtp_password"}),
        "agent",
    );
    end(&w, "r2");
    let r2 = w.retro("r2", None).unwrap();
    assert_eq!(r2.scenarios.len(), 1);
    assert_eq!(r2.scenarios[0].id, r1.scenarios[0].id);
    assert_eq!(std::fs::read_to_string(w.tasklist()).unwrap(), old);
}

// -------------------------------------------------------------------------------------------------------------------
// A model suggests, only proof decides.
// -------------------------------------------------------------------------------------------------------------------

#[test]
fn the_models_findings_are_taken_only_with_real_lines_of_the_run() {
    let w = world();
    let s = step(&w, "1", "Settings");
    let finished = step(&w, "2", "Old form");
    db::step_set_status(&w.db, finished.id, crate::plan::v2::db::Status::Done).unwrap();
    db::run_start(&w.db, w.plan, "r0").unwrap();
    let other_run = w.line(
        "r0",
        Some(s.id),
        "agent",
        "progress",
        "an older run",
        json!({}),
    );
    end(&w, "r0");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    let looked = w.line(
        "r1",
        Some(s.id),
        "agent",
        "progress",
        "looked for the test database for 20 minutes",
        json!({}),
    );
    let handover = w.line(
        "r1",
        Some(s.id),
        "agent",
        "handover_written",
        "next: run the old migration",
        json!({}),
    );
    let (_, asked) = ask(
        &w,
        "r1",
        &s,
        "decision",
        "which table",
        json!({"options": ["a", "b"]}),
        "agent",
    );
    end(&w, "r1");
    db::fact_add(
        &w.db,
        w.plan,
        None,
        "finding",
        "The site runs under WNMP",
        "",
    )
    .unwrap();

    let answer = format!(
        r#"Here is the retro:
{{"project": [
  {{"kind": "fact", "text": "The test database is qc_scratch on localhost", "why": "the step looked for it", "evidence": [{looked}]}},
  {{"kind": "fact", "text": "the site runs under WNMP.", "evidence": [{looked}]}},
  {{"kind": "fact", "text": "Guessed with no proof", "evidence": []}},
  {{"kind": "fact", "text": "From another run", "evidence": [{other_run}]}},
  {{"kind": "fact", "text": "Made up", "evidence": [999999]}},
  {{"kind": "brief", "part": "constraints", "text": "Migrations only add columns", "steps": ["1"], "why": "a migration was rewritten", "evidence": ["{looked}"]}},
  {{"kind": "brief", "part": "constraints", "text": "Bad step", "steps": ["9"], "evidence": [{looked}]}},
  {{"kind": "brief", "part": "goal", "text": "A new goal", "evidence": [{looked}]}}
],
"runner": [
  {{"what": "The handover told the next session to run a migration that was already undone", "must_hold": "A handover names only actions that still hold", "evidence": [{handover}]}},
  {{"what": "Asked the owner which table", "must_hold": "decide it", "evidence": [{asked}]}},
  {{"what": "No proof", "must_hold": "something", "evidence": []}}
]}}"#
    );
    let r = w.retro("r1", Some(&answer)).unwrap();
    assert_eq!(r.read_by, "test-model");

    // The project's: one new fact, one brief lesson (kept as a fact); nothing else kept.
    let facts: Vec<String> = db::facts(&w.db, w.plan)
        .unwrap()
        .into_iter()
        .map(|f| f.text)
        .collect();
    assert_eq!(
        facts,
        vec![
            "The site runs under WNMP",
            "The test database is qc_scratch on localhost",
            "Lesson (constraints): Migrations only add columns"
        ]
    );
    assert_eq!(r.project.len(), 2, "{r:#?}");
    assert_eq!(
        (r.project[0].kind.as_str(), r.project[0].evidence.clone()),
        ("fact", vec![looked])
    );
    // OWNER 2026-12-17: a brief lesson is a plan fact, never a plan change card.
    assert_eq!(r.project[1].kind, "fact");
    assert_eq!(
        r.project[1].text,
        "Lesson (constraints): Migrations only add columns"
    );
    assert!(change::pending(&w.db, w.plan).unwrap().is_empty());
    // Nothing is asked and the brief is not changed by the retro.
    assert!(
        db::plan_get(&w.db, w.plan)
            .unwrap()
            .brief
            .constraints
            .is_empty()
    );
    assert!(!crate::inbox::list(&w.db).unwrap().iter().any(|i| {
        i.key
            .as_deref()
            .is_some_and(|k| k.starts_with(crate::inbox::CHANGE_KEY_PREFIX))
    }));

    let not_taken = r.not_taken.join("\n");
    for why in [
        "the plan has this fact already",
        "Guessed with no proof: it names no timeline line",
        &format!("From another run: this run's timeline has no line {other_run}"),
        "Made up: this run's timeline has no line 999999",
        "Bad step: the plan has no step 9",
        "A new goal: the retro does not change the plan's goal",
        "Asked the owner which table: the code found this mistake already",
        "No proof: it names no timeline line",
    ] {
        assert!(not_taken.contains(why), "missing {why:?} in:\n{not_taken}");
    }

    // The runner's: the code's mistake and the model's, each a scenario.
    assert_eq!(kinds(&r), vec!["not_owner_question", "model"]);
    let m = &r.scenarios[1];
    assert_eq!(
        (m.by.as_str(), m.evidence.clone(), m.step.as_str()),
        ("test-model", vec![handover], "1")
    );
    // The model's runner mistake stays in Jagnar's record too: the tasklist is not made.
    assert!(!w.tasklist().exists());
}

/// A brief line bears on every step still to run: a lesson about a done step is kept while another step waits, and is
/// closed at once only when every step of the plan is done already.
#[test]
fn a_brief_line_is_kept_while_a_step_waits_and_closed_when_all_are_done() {
    let w = world();
    let first = step(&w, "1", "Count");
    let second = step(&w, "2", "Show");
    db::step_set_status(&w.db, first.id, crate::plan::v2::db::Status::Done).unwrap();
    db::run_start(&w.db, w.plan, "r1").unwrap();
    let looked = w.line(
        "r1",
        Some(first.id),
        "agent",
        "progress",
        "edited a test outside the step",
        json!({}),
    );
    end(&w, "r1");
    let answer = format!(
        r#"{{"project": [{{"kind": "brief", "part": "constraints", "text": "Tests outside the step are not edited", "steps": ["1"], "evidence": [{looked}]}}], "runner": []}}"#
    );
    let r = w.retro("r1", Some(&answer)).unwrap();
    assert_eq!(r.project.len(), 1, "{r:#?}");
    assert!(
        change::pending(&w.db, w.plan).unwrap().is_empty(),
        "never a card"
    );

    db::step_set_status(&w.db, second.id, crate::plan::v2::db::Status::Done).unwrap();
    db::run_start(&w.db, w.plan, "r2").unwrap();
    let looked = w.line(
        "r2",
        Some(second.id),
        "agent",
        "progress",
        "looked for the word list",
        json!({}),
    );
    end(&w, "r2");
    let answer = format!(
        r#"{{"project": [{{"kind": "brief", "part": "design", "text": "The word list lives in data/words.txt", "steps": ["2"], "evidence": [{looked}]}}], "runner": []}}"#
    );
    let r = w.retro("r2", Some(&answer)).unwrap();
    assert!(r.project.is_empty(), "{r:#?}");
    let not_taken = r.not_taken.join("\n");
    assert!(
        not_taken.contains(
            "The word list lives in data/words.txt: every step of the plan is done already"
        ),
        "{not_taken}"
    );
    assert!(change::pending(&w.db, w.plan).unwrap().is_empty());
}

#[test]
fn an_answer_that_cannot_be_read_keeps_nothing_of_the_models_but_keeps_what_the_code_proves() {
    let w = world();
    let s = step(&w, "1", "Mail");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    ask(
        &w,
        "r1",
        &s,
        "secret",
        "the SMTP password",
        json!({"name": "SMTP_PASSWORD"}),
        "agent",
    );
    ask(
        &w,
        "r1",
        &s,
        "secret",
        "the SMTP password",
        json!({"name": "SMTP_PASSWORD"}),
        "agent",
    );
    end(&w, "r1");
    let r = w
        .retro("r1", Some("I think the run went fine overall."))
        .unwrap();
    assert!(r.read_by.contains("could not be read"), "{}", r.read_by);
    assert!(r.project.is_empty() && r.not_taken.is_empty());
    assert_eq!(kinds(&r), vec!["asked_twice"]);
    assert!(db::facts(&w.db, w.plan).unwrap().is_empty());
}

#[test]
fn with_no_model_the_retro_still_keeps_what_the_code_proves() {
    let w = world();
    let s = step(&w, "1", "Mail");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    ask(
        &w,
        "r1",
        &s,
        "secret",
        "the SMTP password",
        json!({"name": "SMTP_PASSWORD"}),
        "agent",
    );
    ask(
        &w,
        "r1",
        &s,
        "secret",
        "the SMTP password",
        json!({"name": "SMTP_PASSWORD"}),
        "agent",
    );
    end(&w, "r1");

    let env = FakeEnv::new();
    let asked = Arc::new(Mutex::new(Vec::<String>::new()));
    let kept = asked.clone();
    env.set_agent(move |call| {
        assert_eq!(call.mode, "plan", "the retro's reader is read-only");
        kept.lock().unwrap().push(call.prompt.to_string());
        AgentReply {
            result: Some("the model is down".into()),
            is_error: true,
            ..Default::default()
        }
    });
    let setup = TurnSetup {
        provider: "codex".into(),
        ruled: true,
        ..Default::default()
    };
    let iv = Interviewer {
        db: &w.db,
        env: &env,
        setup: &setup,
        model: "test-model",
        reader: "test-model",
    };
    let r = retro(&iv, &w.db, w.plan, "r1", w.root(), &w.tasklist()).unwrap();
    assert!(
        r.read_by.starts_with("no model read the timeline"),
        "{}",
        r.read_by
    );
    assert_eq!(kinds(&r), vec!["asked_twice"]);

    // The model was shown the run's timeline with its line numbers and the mistake already found.
    let asked = asked.lock().unwrap().clone();
    assert_eq!(asked.len(), 1);
    assert!(asked[0].starts_with(SYSTEM), "{}", asked[0]);
    assert!(
        asked[0].contains("Runner mistakes already found")
            && asked[0].contains("step 1 agent step_blocked: secret: the SMTP password"),
        "{}",
        asked[0]
    );

    // Once per run: asked again, the model is not asked again.
    let again = retro(&iv, &w.db, w.plan, "r1", w.root(), &w.tasklist()).unwrap();
    assert_eq!(again, r);
    assert_eq!(asked.len(), 1);
    assert!(
        window_prompt(&w.db, w.plan, "r1", w.root())
            .unwrap()
            .is_none()
    );
}

#[test]
fn the_ids_and_the_answer_are_read_by_code() {
    assert_eq!(
        scenario_id("asked_twice|secret|smtp_password"),
        scenario_id("asked_twice|secret|smtp_password")
    );
    assert_ne!(
        scenario_id("asked_twice|secret|a"),
        scenario_id("asked_twice|secret|b")
    );
    assert!(parse("no json here").is_none());
    assert!(parse(r#"{"other": 1}"#).is_none());
    let s = parse(r#"{"project": [{"kind": "fact", "text": "x", "evidence": ["[4]", 5, "x"]}]}"#)
        .unwrap();
    assert_eq!(s.project[0].evidence, vec![4, 5]);
    assert!(s.runner.is_empty());
}

#[test]
fn a_question_asked_a_third_time_is_one_scenario_with_every_line() {
    let w = world();
    let s = step(&w, "1", "Mail");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    let (_, a) = ask(
        &w,
        "r1",
        &s,
        "secret",
        "the SMTP password",
        json!({"name": "SMTP_PASSWORD"}),
        "agent",
    );
    let (_, b) = ask(
        &w,
        "r1",
        &s,
        "secret",
        "the SMTP password",
        json!({"name": "SMTP_PASSWORD"}),
        "agent",
    );
    let (_, c) = ask(
        &w,
        "r1",
        &s,
        "secret",
        "the SMTP password",
        json!({"name": "SMTP_PASSWORD"}),
        "agent",
    );
    end(&w, "r1");
    let r = w.retro("r1", None).unwrap();
    assert_eq!(kinds(&r), vec!["asked_twice"]);
    assert_eq!(r.scenarios[0].evidence, vec![a, b, c]);
    assert!(!w.tasklist().exists());
}

// -------------------------------------------------------------------------------------------------------------------
// Where each kind goes: runner mistakes stay in Jagnar, only the project's follow-up reaches its tasklist.
// -------------------------------------------------------------------------------------------------------------------

fn timeline_line(w: &World) -> i64 {
    let s = step(w, "1", "Settings");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    let l = w.line(
        "r1",
        Some(s.id),
        "agent",
        "progress",
        "the save button does nothing on an empty form",
        json!({}),
    );
    end(w, "r1");
    l
}

#[test]
fn only_a_project_followup_is_written_to_the_tasklist_and_a_runner_mistake_is_not() {
    let w = world();
    std::fs::write(w.tasklist(), "# Tasks\n\n## Later\n\nkept\n").unwrap();
    let l = timeline_line(&w);
    let l2 = w.line(
        "r1",
        None,
        "agent",
        "progress",
        "the judge asked about a path",
        json!({}),
    );
    let answer = format!(
        r#"{{"project": [
  {{"kind": "followup", "text": "Saving an empty settings form does nothing", "why": "seen while testing", "evidence": [{l}]}},
  {{"kind": "runner", "text": "The judge asked the owner for a path the plan names", "why": "read the plan first", "evidence": [{l2}]}},
  {{"kind": "", "text": "No label at all", "evidence": [{l}]}},
  {{"kind": "mystery", "text": "Odd label", "evidence": [{l}]}}
],
"runner": [{{"what": "A reviewer repeated an old finding", "must_hold": "findings are new", "evidence": [{l}]}}]}}"#
    );
    let r = w.retro("r1", Some(&answer)).unwrap();
    let kinds_of: Vec<&str> = r.project.iter().map(|p| p.kind.as_str()).collect();
    assert_eq!(kinds_of, vec!["followup"]);
    // Both runner items (the labelled one and the relabelled one) are Jagnar's scenarios.
    assert_eq!(r.scenarios.len(), 2, "{r:#?}");
    // Unlabelled and unknown labels stay inside Jagnar, as not taken.
    let nt = r.not_taken.join("\n");
    assert!(
        nt.contains("No label at all") && nt.contains("Odd label"),
        "{nt}"
    );
    assert!(nt.contains("stays in Jagnar"), "{nt}");

    let text = std::fs::read_to_string(w.tasklist()).unwrap();
    assert!(text.contains(SECTION), "{text}");
    assert!(
        text.contains("Saving an empty settings form does nothing"),
        "{text}"
    );
    for leak in [
        "judge asked the owner",
        "reviewer repeated",
        "No label at all",
        "Odd label",
        "Must hold",
        "RS-",
    ] {
        assert!(
            !text.contains(leak),
            "{leak} leaked into the tasklist:\n{text}"
        );
    }
    assert!(text.starts_with("# Tasks\n\n## Later\n\nkept\n"), "{text}");
    // The end report keeps the runner scenarios.
    assert!(r.scenarios.iter().all(|s| s.by == "test-model"));
}

#[test]
fn a_followup_is_written_once_and_a_run_with_only_runner_items_never_creates_the_tasklist() {
    let w = world();
    let l = timeline_line(&w);
    let only_runner = format!(
        r#"{{"project": [], "runner": [{{"what": "The planner guessed a host", "must_hold": "ask first", "evidence": [{l}]}}]}}"#
    );
    let r = w.retro("r1", Some(&only_runner)).unwrap();
    assert_eq!(r.scenarios.len(), 1);
    assert!(!w.tasklist().exists());

    // The writer itself: the same follow-up twice in one answer, then again later, lands once.
    let f = ProjectFinding {
        kind: "followup".into(),
        text: "Empty form saves nothing".into(),
        part: String::new(),
        why: String::new(),
        evidence: vec![l],
        id: 0,
        by: "test-model".into(),
    };
    let said = write_followups(
        &w.tasklist(),
        &[f.clone(), f.clone()],
        "r1",
        "Theme release",
    );
    assert!(said.starts_with("written to"), "{said}");
    let text = std::fs::read_to_string(w.tasklist()).unwrap();
    assert_eq!(text.matches(&followup_id(&f.text)).count(), 1, "{text}");
    let again = write_followups(
        &w.tasklist(),
        std::slice::from_ref(&f),
        "r2",
        "Theme release",
    );
    assert!(again.contains("already"), "{again}");
    assert_eq!(std::fs::read_to_string(w.tasklist()).unwrap(), text);
    // A fact or a plan change is never a tasklist line.
    let fact = ProjectFinding {
        kind: "fact".into(),
        text: "the site runs under WNMP".into(),
        ..f
    };
    let none = write_followups(&w.tasklist(), &[fact], "r3", "Theme release");
    assert!(none.contains("nothing was written"), "{none}");
    assert_eq!(std::fs::read_to_string(w.tasklist()).unwrap(), text);
}

#[test]
fn the_prompt_asks_the_model_to_label_every_item() {
    for word in [
        "followup",
        "\"fact\"",
        "\"brief\"",
        "never go in the project's list",
        "no label",
    ] {
        assert!(SYSTEM.contains(word), "{word}");
    }
}

/// A retro answer with one project follow-up on the run's own timeline line.
fn followup_answer(w: &World) -> String {
    let l = timeline_line(w);
    format!(
        r#"{{"project": [{{"kind": "followup", "text": "Saving an empty settings form does nothing", "why": "seen while testing", "evidence": [{l}]}}]}}"#
    )
}

/// A project folder in the world's temp folder, with a copy of it made for run "r1" (timeline names the copy).
fn copy_run(w: &World) -> (PathBuf, crate::copy_first::CopyState) {
    let real = w.root().join("site");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("a.php"), "<?php // a\n").unwrap();
    std::fs::write(real.join(TASKLIST), "# Tasks\n\nold\n").unwrap();
    let id = format!("c{}", uuid::Uuid::new_v4().simple());
    let st = crate::copy_first::make(&real, &id, &[]).unwrap();
    w.line(
        "r1",
        None,
        "runner",
        "copy_first",
        "a copy",
        json!({"copy": id}),
    );
    (real, st)
}

fn retro_in(w: &World, real: &Path) -> Retro {
    let answer = followup_answer(w);
    super::run(
        &w.db,
        &w.db,
        w.plan,
        "r1",
        real,
        &real.join(TASKLIST),
        Some(&answer),
        "test-model",
    )
    .unwrap()
}

#[test]
fn a_copy_run_writes_its_followups_into_the_copy_and_the_project_stays_as_it_is() {
    let w = world();
    let (real, st) = copy_run(&w);
    crate::copy_first::finish(&st.run_id, false).unwrap();
    let r = retro_in(&w, &real);
    let copy = PathBuf::from(&st.copy);
    let in_copy = std::fs::read_to_string(copy.join(TASKLIST)).unwrap();
    assert!(
        in_copy.contains("Saving an empty settings form does nothing") && in_copy.contains("old"),
        "{in_copy}"
    );
    assert_eq!(
        std::fs::read_to_string(real.join(TASKLIST)).unwrap(),
        "# Tasks\n\nold\n",
        "the project's tasklist is untouched"
    );
    assert!(r.tasklist.contains("in the run's copy"), "{}", r.tasklist);
    assert!(
        w.events(RETRO_EVENT)[0]
            .reason
            .contains("in the run's copy"),
        "the timeline line says where it wrote"
    );

    // Apply brings the changed tasklist over.
    crate::copy_first::apply(&st.run_id).unwrap();
    let applied = std::fs::read_to_string(real.join(TASKLIST)).unwrap();
    assert!(
        applied.contains("Saving an empty settings form does nothing"),
        "{applied}"
    );
}

#[test]
fn a_copy_that_gained_the_tasklist_brings_the_new_file_over_with_apply() {
    let w = world();
    let real = w.root().join("site");
    std::fs::create_dir_all(&real).unwrap();
    std::fs::write(real.join("a.php"), "a\n").unwrap();
    let id = format!("c{}", uuid::Uuid::new_v4().simple());
    let st = crate::copy_first::make(&real, &id, &[]).unwrap();
    w.line(
        "r1",
        None,
        "runner",
        "copy_first",
        "a copy",
        json!({"copy": id}),
    );
    crate::copy_first::finish(&id, false).unwrap();
    retro_in(&w, &real);
    assert!(
        !real.join(TASKLIST).exists(),
        "the project has no tasklist yet"
    );
    assert!(Path::new(&st.copy).join(TASKLIST).is_file());
    crate::copy_first::apply(&id).unwrap();
    let text = std::fs::read_to_string(real.join(TASKLIST)).unwrap();
    assert!(
        text.contains("Saving an empty settings form does nothing"),
        "{text}"
    );
}

#[test]
fn a_run_without_a_copy_or_with_its_copy_applied_writes_to_the_project() {
    let w = world();
    let r = retro_in(&w, w.root());
    let text = std::fs::read_to_string(w.tasklist()).unwrap();
    assert!(
        text.contains("Saving an empty settings form does nothing"),
        "{text}"
    );
    assert!(!r.tasklist.contains("copy"), "{}", r.tasklist);

    let w = world();
    let (real, st) = copy_run(&w);
    crate::copy_first::finish(&st.run_id, true).unwrap();
    retro_in(&w, &real);
    let text = std::fs::read_to_string(real.join(TASKLIST)).unwrap();
    assert!(
        text.contains("Saving an empty settings form does nothing"),
        "{text}"
    );
}

/// A brief line that keeps steps apart (or asks for one file per step) is taken only when two lanes really changed the
/// same file in the run; a plain guess from lanes that never clashed is not taken.
#[test]
fn a_keep_apart_line_is_taken_only_after_a_real_lane_clash() {
    let w = world();
    let first = step(&w, "1", "Count");
    step(&w, "2", "Show");
    step(&w, "3", "Save");
    let answer = |looked: i64| {
        format!(
            r#"{{"project": [{{"kind": "brief", "part": "constraints", "text": "Steps 2 and 3 do not work at the same time", "steps": ["2", "3"], "lanes": true, "evidence": [{looked}]}}], "runner": []}}"#
        )
    };

    db::run_start(&w.db, w.plan, "r1").unwrap();
    let waited = w.line(
        "r1",
        Some(first.id),
        "runner",
        "lane_waits",
        "step 3 waits for step 2",
        json!({}),
    );
    end(&w, "r1");
    let r = w.retro("r1", Some(&answer(waited))).unwrap();
    assert!(r.project.is_empty(), "{r:#?}");
    assert!(
        r.not_taken
            .join("\n")
            .contains("no two lanes changed the same file in this run"),
        "{r:#?}"
    );
    assert!(change::pending(&w.db, w.plan).unwrap().is_empty());

    db::run_start(&w.db, w.plan, "r2").unwrap();
    let clash = w.line(
        "r2",
        Some(first.id),
        "runner",
        super::super::run::lanerun::LANE_CLASH_EVENT,
        "step 2 (lane 1) changed src/app.js, which step 3 (lane 2) changed too",
        json!({"path": "src/app.js"}),
    );
    end(&w, "r2");
    let r = w.retro("r2", Some(&answer(clash))).unwrap();
    assert_eq!(r.project.len(), 1, "{r:#?}");
    assert!(
        change::pending(&w.db, w.plan).unwrap().is_empty(),
        "a lesson, never a card"
    );
}
