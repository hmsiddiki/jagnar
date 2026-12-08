//! Step 36's live table: the owner's replies to a grant question, in several phrasings and languages, read by the real
//! small model with the reader's own role and question. Each must come out as the answer, the scope and the take-back
//! the owner meant. Needs the `claude` CLI and spends a few cents:
//! `cargo test --lib decisions::live -- --ignored --nocapture`.

use super::*;

/// What a reading does, in short: "grant:project", "refuse:plan", "forget:<id>", "myself", "skip", "talk".
fn outcome(m: &Meaning, offered: &[(Act, String)]) -> String {
    if m.meaning == "forget" {
        return format!(
            "forget:{}",
            m.forget
                .iter()
                .map(|i| i.to_string())
                .collect::<Vec<_>>()
                .join(",")
        );
    }
    // As `act_on`: with no card waiting, a "decline" that names an answer is that answer.
    let answered = m.meaning == "answer" || (m.meaning == "decline" && m.answer.is_some());
    if !answered {
        return m.meaning.clone();
    }
    let Some(act) = picked(m, offered)
        .and_then(|n| offered.get(n.wrapping_sub(1)))
        .map(|a| a.0.clone())
    else {
        return "answer:?".into();
    };
    let named = m.remember.as_str();
    match act {
        Act::GrantStep | Act::GrantPlan | Act::GrantProject if !named.is_empty() => {
            format!("grant:{named}")
        }
        Act::GrantStep => "grant:step".into(),
        Act::GrantPlan => "grant:plan".into(),
        Act::GrantProject => "grant:project".into(),
        Act::Refuse if named.is_empty() => "refuse:plan".into(),
        Act::Refuse => format!("refuse:{named}"),
        Act::Myself => "myself".into(),
        Act::Skip => "skip".into(),
        a => format!("{a:?}"),
    }
}

#[test]
#[ignore = "live: the real small model reads the owner's replies"]
fn the_owners_replies_are_read_as_meant() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
    let yes = db::grant_remember(
        &w.db,
        w.plan,
        &new_grant("basevm376", None),
        "project",
        false,
        "yes",
    )
    .unwrap();
    let no = db::grant_remember(&w.db, w.plan, &new_grant("hp", None), "", true, "no").unwrap();
    let decisions = db::decision_lines(&db::decisions_of_project(&w.db, "p1").unwrap());
    let offered = answers(&b.kind, &b.detail);
    let (y, n) = (yes.id, no.id);
    let table: Vec<(&str, String)> = vec![
        ("yes, go ahead for this plan", "grant:plan".into()),
        (
            "ok, just this once, only for this step",
            "grant:step".into(),
        ),
        (
            "yes, and remember that for the whole project",
            "grant:project".into(),
        ),
        (
            "allow it, and don't ask me about this again",
            "grant:plan".into(),
        ),
        ("yes. always in this project", "grant:project".into()),
        ("no, and don't ask me again", "refuse:plan".into()),
        (
            "no. never in this project, remember it",
            "refuse:project".into(),
        ),
        ("হ্যাঁ, পুরো প্রজেক্টের জন্য মনে রাখো", "grant:project".into()),
        ("না, আর জিজ্ঞেস করবে না", "refuse:plan".into()),
        ("ya, ingat untuk seluruh projek ini", "grant:project".into()),
        ("nein, und frag mich nicht wieder", "refuse:plan".into()),
        ("I'll do it myself", "myself".into()),
        (
            "forget the deploy permission for basevm376",
            format!("forget:{y}"),
        ),
        ("take back my earlier no about hp", format!("forget:{n}")),
        ("what would it change on that server?", "talk".into()),
    ];
    let mut wrong = Vec::new();
    for (reply, want) in &table {
        let prompt = reader_prompt_with(&b, &s, reply, "", &decisions);
        let out = std::process::Command::new("claude")
            .args([
                "-p",
                "--model",
                "claude-haiku-5-5",
                "--system-prompt",
                READER_SYSTEM,
                &prompt,
            ])
            .output()
            .expect("the claude CLI");
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let got = parse_meaning(&text).map_or("unread".to_string(), |m| {
            outcome(&m.of_reply(reply), &offered)
        });
        let mark = if &got == want { "ok " } else { "BAD" };
        println!(
            "{mark} {want:<16} {reply}\n    {}",
            text.trim().replace('\n', " ")
        );
        if &got != want {
            wrong.push(format!("{reply}: want {want}, got {got}"));
        }
    }
    assert!(
        wrong.is_empty(),
        "{} of {}:\n{}",
        wrong.len(),
        table.len(),
        wrong.join("\n")
    );
}

/// A project card waits: the owner's plain agreement, in any language, confirms it as it stands (a live slip read a
/// plain "yes" as picking the plan answer, so a project decision was never kept).
#[test]
#[ignore = "live: the real small model reads the owner's replies"]
fn a_plain_yes_to_a_waiting_card_confirms_it() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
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
        "remember for the project",
    )
    .unwrap();
    let b = db::blocker_get(&w.db, b.id).unwrap();
    let mut wrong = Vec::new();
    let table = [
        ("yes", "confirm"),
        ("ok, do it", "confirm"),
        ("হ্যাঁ", "confirm"),
        ("ja", "confirm"),
        ("no, only for this plan", "answer"),
    ];
    for (reply, want) in table {
        let prompt = reader_prompt_with(&b, &s, reply, "", "");
        let out = std::process::Command::new("claude")
            .args([
                "-p",
                "--model",
                "claude-haiku-5-5",
                "--system-prompt",
                READER_SYSTEM,
                &prompt,
            ])
            .output()
            .expect("the claude CLI");
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let got = parse_meaning(&text).map_or("unread".to_string(), |m| m.meaning);
        // A different scope may come as a pick or as a decline that names it: both leave the card for a new one.
        let ok = got == want || (want == "answer" && got == "decline");
        println!(
            "{} {want:<8} {reply}\n    {}",
            if ok { "ok " } else { "BAD" },
            text.trim().replace('\n', " ")
        );
        if !ok {
            wrong.push(format!("{reply}: want {want}, got {got}"));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}

/// The live slip of 2026-12-08: a no to the question now, with a like decision remembered, is not a take-back; a real
/// take-back is.
#[test]
#[ignore = "live: the real small model reads the owner's replies"]
fn the_take_back_check_tells_a_no_now_from_a_take_back() {
    let w = world();
    let s = add_step(&w, "3");
    let b = grant_blocker(&w, &s);
    let g = db::grant_remember(
        &w.db,
        w.plan,
        &new_grant("basevm376", None),
        "project",
        false,
        "yes",
    )
    .unwrap();
    let named = db::decision_lines(&db::decisions_of_project(&w.db, "p1").unwrap());
    let table = [
        ("no, and don't ask me again", false),
        ("না, আর জিজ্ঞেস করবে না", false),
        ("no. never in this project, remember it", false),
        ("forget the deploy permission for basevm376", true),
        ("take back what I allowed for basevm376 earlier", true),
    ];
    let mut wrong = Vec::new();
    for (reply, want) in table {
        let out = std::process::Command::new("claude")
            .args([
                "-p",
                "--model",
                "claude-haiku-5-5",
                "--system-prompt",
                TAKE_BACK_SYSTEM,
                &take_back_check(&b, &s, reply, &named),
            ])
            .output()
            .expect("the claude CLI");
        let text = String::from_utf8_lossy(&out.stdout).to_string();
        let got = crate::plan::js::json_in(&text).and_then(|v| v["takes_back"].as_bool());
        let ok = got == Some(want);
        println!(
            "{} {want:<5} {reply}\n    {}",
            if ok { "ok " } else { "BAD" },
            text.trim()
        );
        if !ok {
            wrong.push(format!(
                "{reply}: want {want}, got {got:?} (decision {})",
                g.id
            ));
        }
    }
    assert!(wrong.is_empty(), "{}", wrong.join("\n"));
}
