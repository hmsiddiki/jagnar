//! Remembered owner decisions (PLAN-RUNNER-V2 step 36): a yes or a no the owner asked to be remembered holds for the
//! step, the plan (the default) or the whole project, never beyond it; a "no" refuses the act and is not asked again;
//! a decision followed says when it was given; any chat of the project takes one back with the owner's confirm, at
//! once, also in a step at work.

use super::*;
use crate::plan::v2::change::{self, Edit};
use crate::plan::v2::commands::{Action, Kind, Op};
use crate::plan::v2::grants::{self, Gate};

fn host_op(host: &str, action: Action) -> Op {
    Op {
        kind: Kind::Host,
        target: host.into(),
        action,
        host: None,
    }
}

fn gate_for(w: &World, plan: i64, s: Option<&Step>) -> Gate {
    Gate::for_step(
        &w.db,
        plan,
        s.map(|s| s.id),
        &w.root,
        &w.root.join("PLAN.md"),
    )
    .unwrap()
}

fn new_grant<'a>(target: &'a str, step_id: Option<i64>) -> db::NewGrant<'a> {
    db::NewGrant {
        step_id,
        target_kind: "host",
        target,
        action: "deploy",
        granted_by: "owner",
        why: "deploy the page",
    }
}

/// Another plan, in project `project`, with one step.
fn other_plan(w: &World, project: &str, file: &str) -> (i64, Step) {
    let plan = db::plan_open(&w.db, project, file, "Other plan")
        .unwrap()
        .id;
    let s = db::step_add(
        &w.db,
        plan,
        &NewStep {
            number: "1".into(),
            title: "Deploy".into(),
            goal: "It is online".into(),
            ..Default::default()
        },
    )
    .unwrap();
    (plan, s)
}

#[test]
fn a_project_grant_holds_in_every_plan_of_the_project_and_never_beyond_it() {
    let w = world();
    let s = add_step(&w, "3");
    let g = db::grant_remember(
        &w.db,
        w.plan,
        &new_grant("basevm376", Some(s.id)),
        "project",
        false,
        "yes, remember it for this project",
    )
    .unwrap();
    assert_eq!(
        (g.scope.as_str(), g.step_id),
        ("project", None),
        "a project grant is not tied to the step"
    );
    let (same, same_step) = other_plan(&w, "p1", "OTHER.md");
    let (elsewhere, elsewhere_step) = other_plan(&w, "p2", "PLAN.md");
    let deploy = host_op("basevm376", Action::Deploy);
    assert!(
        gate_for(&w, same, Some(&same_step))
            .grant_for(&deploy)
            .is_some()
    );
    assert!(
        gate_for(&w, elsewhere, Some(&elsewhere_step))
            .grant_for(&deploy)
            .is_none(),
        "never beyond the project"
    );
    // The list of a project has it; the other project's has nothing.
    assert_eq!(db::decisions_of_project(&w.db, "p1").unwrap().len(), 1);
    assert!(db::decisions_of_project(&w.db, "p2").unwrap().is_empty());
}

#[test]
fn a_plan_without_a_project_shares_nothing() {
    let w = world();
    let (a, a_step) = other_plan(&w, "", "A.md");
    let (b, b_step) = other_plan(&w, "", "B.md");
    db::grant_remember(
        &w.db,
        a,
        &new_grant("h1", Some(a_step.id)),
        "project",
        false,
        "",
    )
    .unwrap();
    let deploy = host_op("h1", Action::Deploy);
    assert!(gate_for(&w, a, Some(&a_step)).grant_for(&deploy).is_some());
    assert!(gate_for(&w, b, Some(&b_step)).grant_for(&deploy).is_none());
}

#[test]
fn a_step_grant_holds_for_its_step_and_a_plan_grant_for_every_step() {
    let w = world();
    let s3 = add_step(&w, "3");
    let s4 = add_step(&w, "4");
    db::grant_remember(&w.db, w.plan, &new_grant("hs", Some(s3.id)), "", false, "").unwrap();
    db::grant_remember(&w.db, w.plan, &new_grant("hp", None), "", false, "").unwrap();
    let g3 = gate_for(&w, w.plan, Some(&s3));
    let g4 = gate_for(&w, w.plan, Some(&s4));
    assert!(g3.grant_for(&host_op("hs", Action::Deploy)).is_some());
    assert!(g4.grant_for(&host_op("hs", Action::Deploy)).is_none());
    assert!(g4.grant_for(&host_op("hp", Action::Deploy)).is_some());
    let all = db::grants_for(&w.db, w.plan, Some(s3.id)).unwrap();
    let scopes: Vec<&str> = all.iter().map(|g| g.scope.as_str()).collect();
    assert_eq!(scopes, vec!["step", "plan"]);
}

#[test]
fn the_reminder_says_what_when_and_how_far() {
    let g = db::Grant {
        id: 7,
        target_kind: "host".into(),
        target: "basevm376".into(),
        action: "deploy".into(),
        granted_by: "owner".into(),
        scope: "project".into(),
        at: 1_796_745_600, // 8 Dec 2026
        ..Default::default()
    };
    assert_eq!(
        g.reminder(),
        "you allowed deploy host basevm376 on 8 Dec, for this project"
    );
    let no = db::Grant {
        said_no: true,
        scope: "plan".into(),
        ..g.clone()
    };
    assert_eq!(
        no.reminder(),
        "you said no to deploy host basevm376 on 8 Dec, for this plan"
    );
    assert_eq!(db::day(0), "1 Jan");
    assert_eq!(db::day(951_782_400), "29 Feb");
    assert!(grants::grant_why(&g).starts_with("grant 7: you allowed deploy"));
    assert!(grants::denied_why(&no).starts_with("decision 7: you said no to deploy"));
}

#[test]
fn remember_for_the_project_in_words_makes_a_project_grant_with_the_owners_words() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
    set_aside(&w, &s);
    // The owner picks "grant for this step" but says it should hold for the project: the scope the owner named wins.
    model(&w, |_| {
        Some(r#"{"meaning": "answer", "answer": 1, "scope_quote": "for this whole project", "remember": "project"}"#.into())
    });
    let words = "yes, and remember it for this whole project";
    let r = reply(&w.db, &w.db, &reader(&w), b.id, words, Some(RUN)).unwrap();
    let Reply::Card(card) = r else {
        panic!("{r:?}")
    };
    assert!(card.contains("for every plan of this project"), "{card}");
    confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap();
    let all = db::decisions_of_project(&w.db, "p1").unwrap();
    assert_eq!(all.len(), 1);
    assert_eq!(
        (all[0].scope.as_str(), all[0].said_no, all[0].words.as_str()),
        ("project", false, words)
    );
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);
}

#[test]
fn remember_alone_keeps_the_plan_scope_and_step_scope_is_kept() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
    model(&w, |_| {
        Some(r#"{"meaning": "answer", "answer": 2, "scope_quote": "only for this step", "remember": "step"}"#.into())
    });
    let r = reply(
        &w.db,
        &w.db,
        &reader(&w),
        b.id,
        "only for this step",
        Some(RUN),
    )
    .unwrap();
    assert!(r.words().contains("for step 3 only"), "{r:?}");
    confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap();
    let all = db::decisions_of_project(&w.db, "p1").unwrap();
    assert_eq!(all[0].scope, "step");
}

#[test]
fn a_remembered_no_refuses_the_act_and_is_never_asked_again() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
    set_aside(&w, &s);
    model(&w, |_| {
        Some(r#"{"meaning": "answer", "answer": 4, "remember": ""}"#.into())
    });
    let r = reply(
        &w.db,
        &w.db,
        &reader(&w),
        b.id,
        "no, never deploy there",
        Some(RUN),
    )
    .unwrap();
    let Reply::Card(card) = r else {
        panic!("{r:?}")
    };
    assert!(card.starts_with("I'll remember your no to"), "{card}");
    assert!(card.contains("for this plan"), "{card}");
    let Reply::Resolved(done) = confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap() else {
        panic!("resolved")
    };
    assert!(
        done[0].contains("you said no to write host basevm999"),
        "{done:?}"
    );
    assert_eq!(blocker(&w).status, "resolved");
    // The step runs again with a note to do without it.
    assert_eq!(db::step_get(&w.db, s.id).unwrap().status, Status::Open);
    let facts = db::facts(&w.db, w.plan).unwrap();
    assert!(facts.iter().any(|f| f.text.contains("said no to")));
    // The gate refuses it, saying when the owner said no.
    let mut g = gate_for(&w, w.plan, Some(&s));
    let d = g.command("ssh basevm999 'touch /srv/x'", None);
    let grants::Decision::Never(why) = &d else {
        panic!("{d:?}")
    };
    assert!(
        why.contains("you said no to write host basevm999 on"),
        "{why}"
    );
    // Asking again answers from the no: no new blocker.
    let t = tools(&w, &s);
    let again = t
        .run_tool(
            "grant_request",
            &json!({"kind": "host", "target": "basevm999", "action": "write", "why": "deploy the page"}),
        )
        .unwrap_err();
    assert!(again.starts_with("The owner said no"), "{again}");
    let blocked = t
        .run_tool(
            "step_blocked",
            &json!({"kind": "grant", "need": "write host basevm999", "tried": "deploy", "target_kind": "host",
                "target": "basevm999", "action": "write"}),
        )
        .unwrap_err();
    assert!(blocked.starts_with("The owner said no"), "{blocked}");
    assert_eq!(db::blockers(&w.db, w.plan).unwrap().len(), 1);
    // Another plan of the project is still asked: the no was for this plan.
    let (other, other_step) = other_plan(&w, "p1", "OTHER.md");
    let mut og = gate_for(&w, other, Some(&other_step));
    assert!(matches!(
        og.command("ssh basevm999 'touch /srv/x'", None),
        grants::Decision::Need(_)
    ));
}

#[test]
fn a_no_for_the_project_holds_in_its_other_plans() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
    model(&w, |_| {
        Some(r#"{"meaning": "answer", "answer": 4, "scope_quote": "not in this project", "remember": "project"}"#.into())
    });
    let r = reply(
        &w.db,
        &w.db,
        &reader(&w),
        b.id,
        "no, not in this project",
        Some(RUN),
    )
    .unwrap();
    assert!(r.words().contains("every plan of this project"), "{r:?}");
    confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap();
    let (other, other_step) = other_plan(&w, "p1", "OTHER.md");
    let mut og = gate_for(&w, other, Some(&other_step));
    assert!(matches!(
        og.command("ssh basevm999 'touch /srv/x'", None),
        grants::Decision::Never(_)
    ));
}

#[test]
fn the_never_list_is_not_opened_by_a_remembered_yes() {
    let w = world();
    let _s = add_step(&w, "3");
    let (plan, s) = other_plan(&w, "p1", "NEVER.md");
    db::grant_remember(
        &w.db,
        plan,
        &db::NewGrant {
            step_id: None,
            target_kind: "path",
            target: "/",
            action: "delete",
            granted_by: "owner",
            why: "clean up",
        },
        "project",
        false,
        "",
    )
    .unwrap();
    let mut g = gate_for(&w, plan, Some(&s));
    let d = g.command("rm -rf /", None);
    assert!(matches!(d, grants::Decision::Never(_)), "{d:?}");
}

#[test]
fn taken_back_in_the_blocker_chat_with_a_confirm_and_the_question_stays() {
    let w = world();
    let s = add_step(&w, "3");
    let old = db::grant_remember(
        &w.db,
        w.plan,
        &new_grant("hp", None),
        "project",
        false,
        "ok",
    )
    .unwrap();
    let b = grant_blocker(&w, &s);
    let id = old.id;
    model(&w, move |prompt| {
        assert!(
            prompt.contains(&format!("[{id}] you allowed deploy host hp")),
            "the reader sees the decisions: {prompt}"
        );
        Some(format!(r#"{{"meaning": "forget", "forget": [{id}]}}"#))
    });
    let r = reply(
        &w.db,
        &w.db,
        &reader(&w),
        b.id,
        "forget the deploy to hp",
        Some(RUN),
    )
    .unwrap();
    let Reply::Card(card) = r else {
        panic!("{r:?}")
    };
    assert!(
        card.starts_with("I'll take back: you allowed deploy host hp"),
        "{card}"
    );
    // Nothing is taken back before the confirm.
    assert_eq!(db::decisions_of_project(&w.db, "p1").unwrap().len(), 1);
    let r = confirm(&w.db, &w.db, b.id, Some(RUN)).unwrap();
    assert!(
        r.words()
            .starts_with("Taken back: you allowed deploy host hp"),
        "{r:?}"
    );
    assert!(db::decisions_of_project(&w.db, "p1").unwrap().is_empty());
    assert_eq!(events(&w, TAKEN_BACK_EVENT).len(), 1);
    assert_eq!(
        blocker(&w).status,
        "open",
        "the blocker's own question stays"
    );
    // A number that is not this project's is not taken back.
    let (other, _) = other_plan(&w, "p2", "X.md");
    let theirs = db::grant_remember(&w.db, other, &new_grant("hq", None), "", false, "").unwrap();
    assert!(
        db::decision_revoke(&w.db, "p1", theirs.id, "x")
            .unwrap()
            .is_none()
    );
}

#[test]
fn taken_back_in_the_plan_chat_through_the_change_card() {
    let w = world();
    let _s = add_step(&w, "3");
    let g = db::grant_remember(&w.db, w.plan, &new_grant("hp", None), "", true, "no").unwrap();
    let bad = vec![Edit::Forget {
        id: g.id + 100,
        words: String::new(),
    }];
    assert!(change::problems(&w.db, w.plan, &bad).unwrap().is_some());
    let edits = vec![Edit::Forget {
        id: g.id,
        words: "take back that no".into(),
    }];
    assert!(change::problems(&w.db, w.plan, &edits).unwrap().is_none());
    let pc =
        change::propose_edits(&w.db, w.plan, Some(RUN), "owner", "owner asked", edits).unwrap();
    assert!(
        pc.card.contains("Take back: you said no to deploy host hp"),
        "{}",
        pc.card
    );
    assert_eq!(db::denials_for(&w.db, w.plan, None).unwrap().len(), 1);
    let done = change::apply(&w.db, pc.id, Some(RUN)).unwrap();
    assert!(done[0].starts_with("taken back: you said no"), "{done:?}");
    assert!(db::denials_for(&w.db, w.plan, None).unwrap().is_empty());
    // The plan agent's question lists the project's decisions (none left now).
    let other = db::grant_remember(&w.db, w.plan, &new_grant("hz", None), "", false, "").unwrap();
    let p = change::planner_prompt(&w.db, w.plan, None, "", "why can it deploy to hz?").unwrap();
    assert!(
        p.contains(&format!("[{}] you allowed deploy host hz", other.id)),
        "{p}"
    );
}

#[test]
fn a_step_at_work_stops_following_a_decision_taken_back_anywhere() {
    let w = world();
    let s = add_step(&w, "3");
    let g = db::grant_remember(&w.db, w.plan, &new_grant("hp", None), "", false, "").unwrap();
    let id = format!("sess-decisions-{}", g.id);
    grants::gate_session(&id, gate_for(&w, w.plan, Some(&s)), None);
    grants::session_watch(&id, w.db.clone());
    let cmd = json!({"command": "scp a.txt hp:/srv/a.txt"});
    let d = grants::session_decide(&id, "Bash", &cmd).unwrap();
    assert!(d.allowed(), "{d:?}");
    // Followed once: the runner's timeline line says when it was given.
    grants::session_decide(&id, "Bash", &cmd).unwrap();
    let followed = grants::session_take_followed(&id);
    assert_eq!(followed.len(), 1, "{followed:?}");
    assert!(followed[0].1.starts_with("you allowed deploy host hp on"));
    // Taken back by another process (only the database changes): the next request is asked.
    db::decision_revoke(&w.db, "p1", g.id, "take it back").unwrap();
    let d = grants::session_decide(&id, "Bash", &cmd).unwrap();
    assert!(matches!(d, grants::Decision::Need(_)), "{d:?}");
    grants::ungate_session(&id);
}

#[test]
fn a_no_given_while_the_step_works_refuses_at_once_and_a_take_back_drops_it() {
    let w = world();
    let s = add_step(&w, "3");
    let id = format!("sess-denial-{}", s.id);
    grants::gate_session(&id, gate_for(&w, w.plan, Some(&s)), None);
    let no = db::grant_remember(&w.db, w.plan, &new_grant("hn", None), "", true, "no").unwrap();
    grants::session_add_denial(&id, no.clone());
    let cmd = json!({"command": "scp a.txt hn:/srv/a.txt"});
    assert!(matches!(
        grants::session_decide(&id, "Bash", &cmd).unwrap(),
        grants::Decision::Never(_)
    ));
    grants::session_drop_grant(no.id);
    assert!(matches!(
        grants::session_decide(&id, "Bash", &cmd).unwrap(),
        grants::Decision::Need(_)
    ));
    grants::ungate_session(&id);
}

#[test]
fn the_reader_reads_remember_and_forget() {
    let m = parse_meaning(r#"{"meaning": "answer", "answer": 2, "scope_quote": "in this project", "remember": "Project"}"#).unwrap();
    assert_eq!(m.remember, "project");
    let m = parse_meaning(
        r#"{"meaning": "answer", "answer": 2, "scope_quote": "forever", "remember": "forever"}"#,
    )
    .unwrap();
    assert_eq!(m.remember, "", "never beyond the project");
    // A scope with none of the owner's words for it does not count; a project grant read so holds for the plan.
    let m = parse_meaning(
        r#"{"meaning": "answer", "answer": 3, "scope_quote": "", "remember": "project"}"#,
    )
    .unwrap();
    assert_eq!(m.remember, "");
    let offered = answers("grant", &json!({}));
    assert_eq!(picked(&m, &offered), Some(2));
    let m = parse_meaning(r#"{"meaning": "forget", "forget": [3, "[5]"]}"#).unwrap();
    assert_eq!(m.forget, vec![3, 5]);
}

#[test]
fn the_run_screen_and_the_chat_memory_list_the_decisions() {
    let w = world();
    let _s = add_step(&w, "3");
    let (other, _) = other_plan(&w, "p1", "OTHER.md");
    db::grant_remember(
        &w.db,
        other,
        &new_grant("hp", None),
        "project",
        false,
        "yes",
    )
    .unwrap();
    db::grant_remember(&w.db, other, &new_grant("hq", None), "", false, "").unwrap();
    let list = crate::plan::v2::screen::decisions(&w.db, w.plan).unwrap();
    assert_eq!(
        list.len(),
        1,
        "the other plan's own grant does not hold here"
    );
    assert!(list[0].other_plan && list[0].text.contains("host hp"));
    let slice = crate::memory::slice(&w.db, Some("p1"), "deploy", 4000, false).unwrap();
    assert!(
        slice.text.contains("remembered decisions"),
        "{}",
        slice.text
    );
    assert!(
        slice.text.contains("you allowed deploy host hp"),
        "{}",
        slice.text
    );
}

#[path = "decisions_live.rs"]
mod live;

#[test]
fn with_a_card_waiting_the_reader_is_told_a_plain_yes_confirms_it() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
    let fresh = reader_prompt_with(&b, &s, "yes", "", "");
    assert!(fresh.contains("Scope: scope_quote"), "{fresh}");
    let offered = answers(&b.kind, &b.detail);
    let i = offered
        .iter()
        .position(|(a, _)| *a == Act::GrantProject)
        .unwrap();
    choose_with(
        &w.db,
        &w.db,
        b.id,
        i,
        "",
        Some(RUN),
        "project",
        "for the project",
    )
    .unwrap();
    let b = db::blocker_get(&w.db, b.id).unwrap();
    let p = reader_prompt_with(&b, &s, "yes", "", "");
    assert!(
        p.contains("every plan of this project"),
        "the card is shown: {p}"
    );
    assert!(p.contains("meaning \"confirm\""), "{p}");
    assert!(
        !p.contains("is answer 2 (this plan)"),
        "no pick hint while a card waits: {p}"
    );
}

#[test]
fn a_take_back_number_given_as_the_value_counts_and_a_made_up_scope_does_not() {
    let m = parse_meaning(r#"{"meaning": "forget", "value": "7"}"#).unwrap();
    assert_eq!((m.meaning.as_str(), m.forget), ("forget", vec![7]));
    let m = parse_meaning(r#"{"meaning": "answer", "answer": 0}"#).unwrap();
    assert_eq!(m.answer, None, "answers count from 1");
    let made_up = r#"{"meaning": "answer", "scope_quote": "in this project", "remember": "project", "answer": 3}"#;
    let m = parse_meaning(made_up)
        .unwrap()
        .of_reply("allow it, and don't ask me about this again");
    assert_eq!(m.remember, "", "the reply never named the project");
    let m = parse_meaning(made_up)
        .unwrap()
        .of_reply("Yes, always  In this Project.");
    assert_eq!(m.remember, "project");
}

#[test]
fn a_take_back_read_by_mistake_is_checked_and_read_again_as_the_answer() {
    let w = world();
    let s = add_step(&w, "3");
    let old = db::grant_remember(
        &w.db,
        w.plan,
        &new_grant("hp", None),
        "project",
        false,
        "ok",
    )
    .unwrap();
    let b = grant_blocker(&w, &s);
    let id = old.id;
    let checked = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let seen = checked.clone();
    model(&w, move |p| {
        if p.starts_with(TAKE_BACK_SYSTEM) {
            seen.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
            assert!(
                p.contains(&format!("[{id}] you allowed deploy host hp")),
                "{p}"
            );
            return Some(r#"{"takes_back": false}"#.into());
        }
        if p.contains("Earlier decisions of the owner") {
            // The first reading mistakes the no for a take-back of the like decision.
            return Some(format!(r#"{{"meaning": "forget", "forget": [{id}]}}"#));
        }
        Some(r#"{"meaning": "answer", "answer": 4}"#.into())
    });
    let r = reply(
        &w.db,
        &w.db,
        &reader(&w),
        b.id,
        "no, and don't ask me again",
        Some(RUN),
    )
    .unwrap();
    assert_eq!(checked.load(std::sync::atomic::Ordering::SeqCst), 1);
    let Reply::Card(card) = r else {
        panic!("{r:?}")
    };
    assert!(card.starts_with("I'll remember your no"), "{card}");
    assert!(
        db::decisions_of_project(&w.db, "p1").unwrap()[0].id == id,
        "the old decision stays"
    );
}
