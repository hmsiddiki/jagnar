//! Tests of the run screen (PLAN-RUNNER-V2 step 26): doing now, waiting for, spend per step and the timeline pages.

use super::*;
use crate::plan::v2::db::{self, NewStep, Status};
use serde_json::json;

struct World {
    db: Db,
    plan: i64,
}

fn world() -> World {
    let db = Db::open_in_memory().unwrap();
    let plan = db::plan_open(&db, "p1", "PLAN.md", "Theme release")
        .unwrap()
        .id;
    World { db, plan }
}

fn step(w: &World, number: &str, title: &str) -> Step {
    let s = NewStep {
        number: number.into(),
        title: title.into(),
        model: "plan-model".into(),
        ..Default::default()
    };
    db::step_add(&w.db, w.plan, &s).unwrap()
}

fn line(
    w: &World,
    run: Option<&str>,
    step: Option<i64>,
    actor: &str,
    event: &str,
    reason: &str,
) -> i64 {
    db::timeline_add(&w.db, w.plan, run, step, actor, event, reason, &json!({})).unwrap()
}

fn spent(w: &World, step: i64, run: &str, model: &str, cost: f64, finished: bool) {
    let a = db::attempt_start(&w.db, step, run, model, "", "", 0).unwrap();
    if finished {
        db::attempt_finish(&w.db, a.id, "not_yet", 0, "", cost).unwrap();
    }
}

#[test]
fn a_plan_with_no_run_shows_nothing_at_work_and_an_unsigned_start_form_as_waiting() {
    let w = world();
    step(&w, "1", "Settings page");
    let s = screen(&w.db, w.plan).unwrap();
    assert!(s.run.is_none());
    assert!(s.doing.is_empty());
    assert!(s.waiting.is_empty());
    assert!(s.spend.is_empty());
    assert_eq!(s.title, "Theme release");

    w.db.conn()
        .execute(
            "INSERT INTO v2_start_forms (plan_id, status, proposed_at) VALUES (?1, 'proposed', 1)",
            [w.plan],
        )
        .unwrap();
    let s = screen(&w.db, w.plan).unwrap();
    assert_eq!(s.waiting.len(), 1);
    assert_eq!(s.waiting[0].kind, "start_form");
    assert!(s.waiting[0].text.contains("not signed"));
    assert!(!s.waiting[0].yours.is_empty());
}

#[test]
fn doing_now_is_the_working_step_with_its_newest_line_in_this_run() {
    let w = world();
    let s1 = step(&w, "1", "Settings page");
    let s2 = step(&w, "2", "Release list");
    db::run_start(&w.db, w.plan, "old").unwrap();
    line(
        &w,
        Some("old"),
        Some(s2.id),
        "agent",
        "progress",
        "an older run's line",
    );
    db::run_end(&w.db, "old", "stopped").unwrap();
    db::run_start(&w.db, w.plan, "r1").unwrap();
    db::step_set_status(&w.db, s1.id, Status::Done).unwrap();
    db::step_set_status(&w.db, s2.id, Status::Working).unwrap();
    spent(&w, s2.id, "r1", "fast-model", 0.0, false);
    line(
        &w,
        Some("r1"),
        Some(s2.id),
        "runner",
        "step_started",
        "step 2 started",
    );
    let last = line(
        &w,
        Some("r1"),
        Some(s2.id),
        "agent",
        "progress",
        "writing the list template",
    );

    let s = screen(&w.db, w.plan).unwrap();
    assert_eq!(s.run.as_ref().unwrap().id, "r1");
    assert_eq!(s.run.as_ref().unwrap().status, "running");
    assert_eq!(s.doing.len(), 1);
    let d = &s.doing[0];
    assert_eq!((d.step.as_str(), d.title.as_str()), ("2", "Release list"));
    assert_eq!(d.now, "writing the list template");
    assert_eq!(d.actor, "agent");
    assert_eq!(d.model, "fast-model");
    assert!(d.since.is_some());
    assert_eq!(s.last_event, last);
    assert!(s.waiting.is_empty());

    // Once the run ends, nothing is at work even if a step row was left working.
    db::run_end(&w.db, "r1", "stopped").unwrap();
    let s = screen(&w.db, w.plan).unwrap();
    assert!(s.doing.is_empty());
    assert_eq!(s.run.unwrap().status, "stopped");
}

#[test]
fn a_step_with_no_line_yet_is_shown_starting_with_its_plan_model() {
    let w = world();
    let s1 = step(&w, "1", "Settings page");
    db::run_start(&w.db, w.plan, "r1").unwrap();
    db::step_set_status(&w.db, s1.id, Status::Working).unwrap();
    let s = screen(&w.db, w.plan).unwrap();
    assert_eq!(s.doing[0].now, "starting");
    assert_eq!(s.doing[0].model, "plan-model");
    assert_eq!(s.doing[0].since, None);
    // A step at work is in the spend list before it has spent anything.
    assert_eq!(s.spend.len(), 1);
    assert!(s.spend[0].at_work);
    assert_eq!(s.spend[0].usd, 0.0);
}

#[test]
fn spend_per_step_is_this_run_and_every_run_and_only_for_steps_that_spent_or_work() {
    let w = world();
    let s1 = step(&w, "1", "Settings page");
    let s2 = step(&w, "2", "Release list");
    step(&w, "3", "Not reached");
    db::run_start(&w.db, w.plan, "old").unwrap();
    spent(&w, s1.id, "old", "m", 0.5, true);
    db::run_end(&w.db, "old", "stopped").unwrap();
    db::run_start(&w.db, w.plan, "r1").unwrap();
    spent(&w, s1.id, "r1", "m", 0.25, true);
    spent(&w, s2.id, "r1", "m", 1.0, true);
    spent(&w, s2.id, "r1", "m", 0.5, true);
    db::step_set_status(&w.db, s1.id, Status::Done).unwrap();

    let s = screen(&w.db, w.plan).unwrap();
    let steps: Vec<&str> = s.spend.iter().map(|p| p.step.as_str()).collect();
    assert_eq!(steps, vec!["1", "2"]);
    assert_eq!(s.spend[0].status, "done");
    assert!((s.spend[0].usd - 0.75).abs() < 1e-9);
    assert!((s.spend[0].run_usd - 0.25).abs() < 1e-9);
    assert!((s.spend[1].usd - 1.5).abs() < 1e-9);
    assert!((s.run_usd - 1.75).abs() < 1e-9);
    assert!((s.usd - 2.25).abs() < 1e-9);
    // Spend never holds anything: no waiting line comes from it.
    assert!(s.waiting.is_empty());
}

#[test]
fn waiting_for_names_blockers_with_their_confirm_change_cards_set_aside_steps_and_waits() {
    let w = world();
    let s1 = step(&w, "1", "Deploy");
    let s2 = step(&w, "2", "Mail");
    let s3 = step(&w, "3", "Docs");
    let s4 = step(&w, "4", "Report page");
    db::run_start(&w.db, w.plan, "r1").unwrap();

    db::step_set_status(&w.db, s1.id, Status::SetAside).unwrap();
    let b1 = db::blocker_add(
        &w.db,
        w.plan,
        Some(s1.id),
        "grant",
        "restart php-fpm on the test host",
        "",
        &[],
    )
    .unwrap();
    db::step_set_status(&w.db, s2.id, Status::SetAside).unwrap();
    let b2 = db::blocker_add(
        &w.db,
        w.plan,
        Some(s2.id),
        "secret",
        "SMTP password",
        "",
        &[],
    )
    .unwrap();
    db::blocker_set_pending(
        &w.db,
        b2.id,
        &json!({"card": "I'll keep it in the credential store. Confirm?"}),
    )
    .unwrap();
    let closed =
        db::blocker_add(&w.db, w.plan, Some(s2.id), "money", "a paid plan", "", &[]).unwrap();
    db::blocker_close(&w.db, closed.id, "resolved", "said no").unwrap();

    w.db.conn()
        .execute(
            "INSERT INTO v2_changes (plan_id, step_id, run_id, proposed_by, why, card, body, status, created_at)
             VALUES (?1, ?2, 'r1', 'doctor', 'too big', 'Step 3 is split into 3a and 3b.', '{}', 'proposed', 1)",
            [w.plan, s3.id],
        )
        .unwrap();

    db::step_set_status(&w.db, s3.id, Status::SetAside).unwrap();
    line(
        &w,
        Some("r1"),
        Some(s3.id),
        "runner",
        "step_set_aside",
        "step 3: its check page does not load; the run goes on",
    );

    db::step_set_status(&w.db, s4.id, Status::Working).unwrap();
    line(
        &w,
        Some("r1"),
        Some(s4.id),
        "runner",
        "limit_wait",
        "step 4: the agent hit its usage limit",
    );

    let s = screen(&w.db, w.plan).unwrap();
    let kinds: Vec<(&str, &str)> = s
        .waiting
        .iter()
        .map(|x| (x.kind.as_str(), x.step.as_str()))
        .collect();
    assert_eq!(
        kinds,
        vec![
            ("limit", "4"),
            ("blocker", "1"),
            ("blocker", "2"),
            ("change", "3"),
            ("set_aside", "3")
        ]
    );
    let grant = &s.waiting[1];
    assert_eq!(grant.text, "A grant: restart php-fpm on the test host");
    assert!(grant.yours.contains("Inbox"));
    assert_eq!(grant.inbox.as_deref(), Some(blockers::key(b1.id).as_str()));
    assert!(s.waiting[2].yours.starts_with("Your confirm: I'll keep it"));
    assert_eq!(s.waiting[3].text, "Step 3 is split into 3a and 3b.");
    assert!(s.waiting[3].inbox.is_some());
    assert!(s.waiting[4].text.contains("does not load"));
    // A wait the run sits out by itself asks nothing of the owner.
    assert!(s.waiting[0].yours.is_empty());

    // The limit over: the step is at work again and waits for nothing.
    line(
        &w,
        Some("r1"),
        Some(s4.id),
        "runner",
        "limit_over",
        "step 4: the usage limit has reset",
    );
    let s = screen(&w.db, w.plan).unwrap();
    assert!(s.waiting.iter().all(|x| x.kind != "limit"));
    assert_eq!(s.doing[0].now, "step 4: the usage limit has reset");
}

#[test]
fn the_timeline_reads_every_line_after_an_id_with_no_cap_and_pages_back_only_when_asked() {
    let w = world();
    let s1 = step(&w, "12", "Settings page");
    let first = line(&w, None, None, "runner", "start_form_signed", "");
    let mut ids = vec![first];
    for i in 0..1500 {
        ids.push(line(
            &w,
            Some("r1"),
            Some(s1.id),
            "agent",
            "progress",
            &format!("line {i}"),
        ));
    }
    let all = page(&w.db, w.plan, 0, None, None).unwrap();
    assert_eq!(all.lines.len(), ids.len());
    assert!(!all.more_before);
    assert_eq!(all.lines[0].text, "start form signed");
    assert_eq!(all.lines[0].step, "");
    assert_eq!(all.lines[1].step, "12");
    assert_eq!(all.lines[1].run_id.as_deref(), Some("r1"));

    let since = page(&w.db, w.plan, ids[1497], None, None).unwrap();
    assert_eq!(
        since.lines.iter().map(|l| l.id).collect::<Vec<_>>(),
        ids[1498..].to_vec()
    );

    let newest = page(&w.db, w.plan, 0, None, Some(10)).unwrap();
    assert_eq!(newest.lines.len(), 10);
    assert!(newest.more_before);
    assert_eq!(newest.lines.last().unwrap().id, *ids.last().unwrap());
    let back = page(&w.db, w.plan, 0, Some(newest.lines[0].id), Some(10)).unwrap();
    assert_eq!(back.lines.last().unwrap().id + 1, newest.lines[0].id);
    let oldest = page(&w.db, w.plan, 0, Some(ids[3]), Some(10)).unwrap();
    assert_eq!(oldest.lines.len(), 3);
    assert!(!oldest.more_before);
}

#[test]
fn spend_per_step_shows_the_tokens_and_seconds_of_this_runs_turns() {
    let w = world();
    let s1 = step(&w, "1", "Settings page");
    db::run_start(&w.db, w.plan, "old").unwrap();
    let old = db::attempt_start(&w.db, s1.id, "old", "m", "", "", 0).unwrap();
    let turn = |input, seconds| db::TurnUse {
        input_tokens: input,
        output_tokens: 100,
        cache_read_tokens: 4000,
        seconds,
        start_tokens: 0,
    };
    db::attempt_set_usage(&w.db, old.id, &turn(9000, 60.0)).unwrap();
    db::run_end(&w.db, "old", "stopped").unwrap();
    db::run_start(&w.db, w.plan, "r1").unwrap();
    for (input, seconds) in [(1000, 30.5), (2000, 90.0)] {
        let a = db::attempt_start(&w.db, s1.id, "r1", "m", "", "", 0).unwrap();
        db::attempt_set_usage(&w.db, a.id, &turn(input, seconds)).unwrap();
    }
    // A turn from before the usage was kept counts as nothing.
    db::attempt_start(&w.db, s1.id, "r1", "m", "", "", 0).unwrap();

    let s = screen(&w.db, w.plan).unwrap();
    assert_eq!(s.spend[0].run_tokens, 1000 + 2000 + 2 * 4100);
    assert!((s.spend[0].run_secs - 120.5).abs() < 1e-9);
}
