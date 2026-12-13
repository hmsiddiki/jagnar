//! The plan's Markdown file as a view of the database (docs/RUNNER-V2.md section 1). The runner writes it after every
//! state change, in today's plan format plus the v2 lines (Goal with numbered requirements, Design, Done when,
//! Allowed), with every heading and line of prose where the import found it. Nobody edits it: an edit made from
//! outside is not read; the view is written again and the timeline says so once. A change to a plan goes through
//! the plan's chat and the owner's confirm.

use super::db::{self, Check, Grant, Status, Step};
use super::import::text_hash;
use crate::store::Db;
use serde_json::json;
use std::path::Path;

/// The line under an owner step that waits for the owner (the part before " (what is ready)").
pub const WAITING_LINE: &str = "Waiting: owner";
/// The line under an owner step the owner does.
pub const SKIPPED_LINE: &str = "Skipped: the owner does this step";
/// The wording older plan files carry for the same line; `import` still reads it.
pub const OLD_SKIPPED_LINE: &str = "Skipped: owner chose to do this himself";

fn mark(s: Status) -> char {
    match s {
        Status::Open | Status::Waiting | Status::Skipped => ' ',
        Status::Working => '-',
        Status::Done | Status::Dropped => 'x',
        Status::SetAside => '!',
    }
}

/// A check's line as the owner reads it: their own words when the check came from words, else made from its spec.
pub fn check_words(c: &Check) -> String {
    if let Some(t) = c.spec["text"].as_str().filter(|t| !t.is_empty()) {
        return t.to_string();
    }
    let s = &c.spec;
    let str_of = |k: &str| s[k].as_str().unwrap_or("").to_string();
    match c.kind.as_str() {
        "tests" => format!(
            "`{}` passes with at least {} tests",
            str_of("command"),
            s["min"].as_u64().unwrap_or(1)
        ),
        "command" => format!("`{}`", str_of("command")),
        "url" => {
            let mut t = format!(
                "{} {}",
                s["method"].as_str().unwrap_or("GET"),
                str_of("url")
            );
            if let Some(st) = s["status"].as_u64().filter(|&v| v != 200) {
                t.push_str(&format!(" answers {st}"));
            }
            if let Some(x) = s["contains"].as_str() {
                t.push_str(&format!(" contains \"{x}\""));
            }
            t
        }
        // The content a file check wants is part of its words: the plan view is read back as the plan, and "exists"
        // alone would drop it (STABLE-FLOWS 0.1.86, Mac: a doctor's `contains "mango"` check showed as "exists").
        "file" if s["exists"].as_bool() == Some(false) => {
            format!("file `{}` does not exist", str_of("path"))
        }
        "file" if !str_of("contains").is_empty() => {
            format!(
                "file `{}` contains \"{}\"",
                str_of("path"),
                str_of("contains")
            )
        }
        "file" => format!("file `{}` exists", str_of("path")),
        _ => c.kind.clone(),
    }
}

fn grant_words(g: &Grant) -> String {
    if g.target_kind == "words" {
        g.target.clone()
    } else {
        format!("{} {} {}", g.action, g.target_kind, g.target)
            .trim()
            .to_string()
    }
}

fn render_step(db: &Db, s: &Step, out: &mut Vec<String>) -> db::Res<()> {
    let mut head = format!("- [{}] **{}. {}**", mark(s.status), s.number, s.title);
    if !s.note.is_empty() {
        head.push(' ');
        head.push_str(&s.note);
    }
    if s.status == Status::Dropped {
        head.push_str(" (dropped by a plan change)");
    }
    out.push(head);
    if !s.goal.is_empty() {
        out.push(format!("  - Goal: {}", s.goal));
        for (i, r) in s.requirements.iter().enumerate() {
            out.push(format!("    {}. {r}", i + 1));
        }
    }
    for d in s.design.lines().filter(|l| !l.trim().is_empty()) {
        out.push(format!("  - Design: {d}"));
    }
    for d in &s.details {
        out.push(format!("  {d}"));
    }
    // One plan line the judge read as several checks (a URL and the words left over) is written once.
    let mut written: Vec<String> = Vec::new();
    for c in db::checks(db, s.plan_id, Some(s.id))? {
        let words = check_words(&c);
        if !written.contains(&words) {
            out.push(format!("  - Done when: {words}"));
            written.push(words);
        }
    }
    for g in db::grants_for(db, s.plan_id, Some(s.id))?
        .iter()
        .filter(|g| g.step_id == Some(s.id))
    {
        out.push(format!("  - Allowed: {}", grant_words(g)));
    }
    if !s.needs.is_empty() {
        out.push(format!("  - Needs: {}", s.needs.join(", ")));
    }
    if !s.model.is_empty() {
        out.push(format!("  - Model: {}", s.model));
    }
    for d in s.done_note.lines().filter(|l| !l.trim().is_empty()) {
        out.push(format!("  - {d}"));
    }
    match s.status {
        Status::Waiting => {
            let ready = db::owner_step(db, s.id)?
                .map(|o| o.ready)
                .unwrap_or_default();
            out.push(if ready.trim().is_empty() {
                format!("  - {WAITING_LINE}")
            } else {
                format!("  - {WAITING_LINE} ({})", ready.trim())
            });
        }
        Status::Skipped => out.push(format!("  - {SKIPPED_LINE}")),
        _ => {}
    }
    Ok(())
}

fn render_brief(db: &Db, plan_id: i64, out: &mut Vec<String>) -> db::Res<()> {
    let p = db::plan_get(db, plan_id)?;
    let b = &p.brief;
    if *b == db::Brief::default() {
        return Ok(());
    }
    out.push("## Brief".into());
    out.push(String::new());
    if !b.goal.is_empty() {
        out.push(format!("- Goal: {}", b.goal));
    }
    for d in &b.done_when {
        out.push(format!("- Done when: {d}"));
    }
    for c in db::checks(db, plan_id, None)? {
        if !b.done_when.iter().any(|d| *d == check_words(&c)) {
            out.push(format!("- Done when: {}", check_words(&c)));
        }
    }
    for d in &b.design {
        if d.why.is_empty() {
            out.push(format!("- Design: {}", d.text));
        } else {
            out.push(format!("- Design: {} (why: {})", d.text, d.why));
        }
    }
    for n in &b.not_doing {
        out.push(format!("- Not doing: {n}"));
    }
    for c in &b.constraints {
        out.push(format!("- Constraint: {c}"));
    }
    out.push(String::new());
    Ok(())
}

/// The plan's Markdown, made from the database.
pub fn render(db: &Db, plan_id: i64) -> db::Res<String> {
    enum Item {
        Text(db::TextBlock),
        Step(Box<Step>),
    }
    let mut items: Vec<(i64, Item)> = db::texts(db, plan_id)?
        .into_iter()
        .map(|t| (t.ord, Item::Text(t)))
        .collect();
    items.extend(
        db::steps(db, plan_id)?
            .into_iter()
            .filter(|s| !s.archived)
            .map(|s| (s.ord, Item::Step(Box::new(s)))),
    );
    items.sort_by_key(|(ord, _)| *ord);

    let mut out: Vec<String> = Vec::new();
    let mut brief_done = false;
    let mut brief_lines = Vec::new();
    render_brief(db, plan_id, &mut brief_lines)?;
    for (_, item) in items {
        match item {
            Item::Text(t) if t.kind == "heading" => {
                // The brief goes before the first section, after the plan's own title.
                if !brief_done && t.level > 1 {
                    out.append(&mut brief_lines);
                    brief_done = true;
                }
                out.push(format!(
                    "{} {}",
                    "#".repeat(t.level.clamp(1, 6) as usize),
                    t.text
                ));
            }
            Item::Text(t) => out.extend(t.text.split('\n').map(str::to_string)),
            Item::Step(s) => {
                if !brief_done {
                    out.append(&mut brief_lines);
                    brief_done = true;
                }
                render_step(db, &s, &mut out)?;
            }
        }
    }
    if !brief_done {
        if out.last().is_some_and(|l| !l.is_empty()) {
            out.push(String::new());
        }
        out.append(&mut brief_lines);
    }
    while out.last().is_some_and(|l| l.is_empty()) {
        out.pop();
    }
    Ok(out.join("\n") + "\n")
}

/// Writes the view to `path`. A file changed from outside since the runner last wrote it is not read: the timeline
/// notes it once (per change) and the view replaces it. Returns true when the file was written.
pub fn write(db: &Db, plan_id: i64, path: &Path, run_id: Option<&str>) -> db::Res<bool> {
    let mut plan = db::plan_get(db, plan_id)?;
    let current = std::fs::read_to_string(path).ok();
    // The one outside edit that is read: the owner ticking `[x]` on a step that waits for him means the owner did it.
    let mut ticked = false;
    if let Some(cur) = &current
        && !plan.md_hash.is_empty()
        && text_hash(cur) != plan.md_hash
        && !super::ownerstep::read_ticks(db, plan_id, cur)?.is_empty()
    {
        ticked = true;
        plan = db::plan_get(db, plan_id)?;
    }
    let text = render(db, plan_id)?;
    if let Some(cur) = &current {
        let h = text_hash(cur);
        if !ticked && !plan.md_hash.is_empty() && h != plan.md_hash && h != text_hash(&text) {
            let said = db::timeline(db, plan_id, 0)?
                .iter()
                .any(|e| e.event == "outside_edit" && e.data["hash"] == json!(h));
            if !said {
                db::timeline_add(
                    db,
                    plan_id,
                    run_id,
                    None,
                    "runner",
                    "outside_edit",
                    "The plan file was changed outside Jagnar. It is only a view and was written again; a change \
                     to the plan goes through the plan's chat.",
                    &json!({"hash": h}),
                )?;
            }
        }
        if *cur == text {
            db::plan_set_md_hash(db, plan_id, &text_hash(&text))?;
            return Ok(false);
        }
    }
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    std::fs::write(path, &text)
        .map_err(|e| rusqlite::Error::ToSqlConversionFailure(Box::new(e)))?;
    db::plan_set_md_hash(db, plan_id, &text_hash(&text))?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::super::import::import_v1;
    use super::*;
    use crate::plan::tasklist;

    const PLAN: &str = "# Release tool\n\nIntro line.\n\n## A. Settings\n\n- [x] **11. Make the table**\n  - Done 2026-12-01: table made\n- [ ] **12. Save the release settings** (settings page)\n  - Goal: the form stores its values\n    1. values saved in qrt_settings\n    2. shown after a reload\n  - Validate: `php vendor/bin/phpunit tests/SettingsTest.php` passes with at least 3 tests\n  - Allowed: host qpfixbase.local (read and write)\n  - Design: PHP under WNMP\n  - Edit settings.php\n  - Needs: 11\n  - Model: claude-sonnet-5-5\n- [!] **12a. Sub step**\n\nA note between steps.\n\n## B. Later\n\n- [ ] **13. Last**\n";

    #[allow(clippy::type_complexity)]
    fn key(
        text: &str,
    ) -> Vec<(
        Option<String>,
        String,
        tasklist::StepStatus,
        Vec<String>,
        Option<String>,
    )> {
        tasklist::parse_plan(text)
            .steps
            .into_iter()
            .map(|s| (s.number, s.title, s.status, s.needs, s.model))
            .collect()
    }

    /// STABLE-FLOWS 0.1.86 (Mac): the doctor's check `fruit.txt` contains "mango" was written in the plan view as
    /// "file `fruit.txt` exists", so reading the view back would have lost what the file must hold.
    #[test]
    fn a_file_check_keeps_what_it_wants_through_its_words() {
        use super::super::import::check_from_words;
        for spec in [
            serde_json::json!({"path": "fruit.txt", "contains": "mango"}),
            serde_json::json!({"path": "old.log", "exists": false}),
            serde_json::json!({"path": "dist/app.js"}),
        ] {
            let c = Check {
                id: 1,
                plan_id: 1,
                step_id: None,
                kind: "file".into(),
                spec: spec.clone(),
                last_ok: None,
                last_output: String::new(),
                last_run_at: None,
            };
            let (kind, back) = check_from_words(&check_words(&c));
            assert_eq!(kind, "file", "{spec}");
            assert_eq!(back["path"], spec["path"], "{spec}");
            assert_eq!(back["contains"], spec["contains"], "{spec}");
            assert_eq!(
                back["exists"].as_bool(),
                Some(spec["exists"].as_bool().unwrap_or(true)),
                "{spec}"
            );
        }
    }

    #[test]
    fn the_view_keeps_steps_prose_and_typed_lines() {
        let db = Db::open_in_memory().unwrap();
        let p = import_v1(&db, "proj", "PLAN.md", PLAN, Some("- [x] **10. Old**\n")).unwrap();
        let view = render(&db, p.id).unwrap();
        assert_eq!(key(&view), key(PLAN));
        assert!(view.starts_with("# Release tool\n\nIntro line.\n\n## A. Settings\n"));
        assert!(view.contains("A note between steps.\n\n## B. Later"));
        assert!(view.contains("  - Done when: `php vendor/bin/phpunit tests/SettingsTest.php` passes with at least 3 tests"));
        assert!(view.contains(
            "  - Goal: the form stores its values\n    1. values saved in qrt_settings\n"
        ));
        assert!(view.contains("  - Allowed: host qpfixbase.local (read and write)"));
        assert!(!view.contains("Old"), "archived steps are not shown");
    }

    #[test]
    fn view_then_import_then_view_is_the_same_text() {
        let db = Db::open_in_memory().unwrap();
        let p = import_v1(&db, "proj", "PLAN.md", PLAN, None).unwrap();
        let view = render(&db, p.id).unwrap();
        let db2 = Db::open_in_memory().unwrap();
        let p2 = import_v1(&db2, "proj", "PLAN.md", &view, None).unwrap();
        assert_eq!(render(&db2, p2.id).unwrap(), view);
    }

    #[test]
    fn the_brief_comes_after_the_title_and_a_state_change_shows() {
        let db = Db::open_in_memory().unwrap();
        let p = import_v1(&db, "proj", "PLAN.md", PLAN, None).unwrap();
        let brief = db::Brief {
            goal: "Release tool publishes".into(),
            design: vec![db::Decision {
                text: "PHP under WNMP".into(),
                why: "owner tests PHP there".into(),
            }],
            ..Default::default()
        };
        db::plan_set_brief(&db, p.id, &brief).unwrap();
        let s = db::step_by_number(&db, p.id, "13").unwrap().unwrap();
        db::step_set_status(&db, s.id, Status::Done).unwrap();
        let view = render(&db, p.id).unwrap();
        assert!(view.contains("Intro line.\n\n## Brief\n\n- Goal: Release tool publishes\n- Design: PHP under WNMP (why: owner tests PHP there)\n\n## A. Settings"));
        assert!(view.contains("- [x] **13. Last**"));
    }

    #[test]
    fn an_outside_edit_is_not_read_the_view_is_written_again_and_said_once() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("PLAN.md");
        std::fs::write(&path, PLAN).unwrap();
        let db = Db::open_in_memory().unwrap();
        let p = import_v1(&db, "proj", "PLAN.md", PLAN, None).unwrap();
        assert!(write(&db, p.id, &path, None).unwrap());
        let view = std::fs::read_to_string(&path).unwrap();
        assert!(
            !write(&db, p.id, &path, None).unwrap(),
            "nothing changed, nothing written"
        );

        let edited = view.replace("Last", "Edited by hand");
        std::fs::write(&path, &edited).unwrap();
        assert!(write(&db, p.id, &path, Some("run1")).unwrap());
        assert_eq!(std::fs::read_to_string(&path).unwrap(), view);
        std::fs::write(&path, &edited).unwrap();
        write(&db, p.id, &path, Some("run1")).unwrap();
        let notes = db::timeline(&db, p.id, 0)
            .unwrap()
            .into_iter()
            .filter(|e| e.event == "outside_edit")
            .count();
        assert_eq!(notes, 1, "the same outside edit is said once");
        assert_eq!(db::steps(&db, p.id).unwrap().last().unwrap().title, "Last");
    }

    /// The two owner-step lines the view writes are read back as the step's state, and the view is the same text.
    #[test]
    fn waiting_and_skipped_owner_steps_survive_view_then_import() {
        let text = "# P\n\n## A. Work\n\n- [ ] **1. Live test**\n  - Waiting: owner (LIVE-TEST.md written)\n- [ ] **2. Sign off**\n  - Skipped: owner chose to do this himself\n- [ ] **3. After**\n  - Needs: 1\n";
        let db = Db::open_in_memory().unwrap();
        let p = import_v1(&db, "proj", "PLAN.md", text, None).unwrap();
        let steps = db::steps(&db, p.id).unwrap();
        assert_eq!(steps[0].status, Status::Waiting);
        assert_eq!(steps[1].status, Status::Skipped);
        assert_eq!(steps[2].status, Status::Open);
        assert!(
            steps[0].details.is_empty() && steps[1].details.is_empty(),
            "{steps:?}"
        );
        let o = db::owner_step(&db, steps[0].id).unwrap().unwrap();
        assert_eq!(
            (o.mode, o.ready.as_str()),
            (db::OwnerMode::LeaveOpen, "LIVE-TEST.md written")
        );
        assert_eq!(
            db::owner_step(&db, steps[1].id).unwrap().unwrap().mode,
            db::OwnerMode::Skip
        );
        // The older plan file's wording is the same state; written again it takes the neutral wording.
        assert_eq!(
            render(&db, p.id).unwrap(),
            text.replace(OLD_SKIPPED_LINE, SKIPPED_LINE)
        );
        let newer = text.replace(OLD_SKIPPED_LINE, SKIPPED_LINE);
        let db2 = Db::open_in_memory().unwrap();
        let p2 = import_v1(&db2, "proj", "PLAN.md", &newer, None).unwrap();
        assert_eq!(db::steps(&db2, p2.id).unwrap()[1].status, Status::Skipped);
        assert_eq!(render(&db2, p2.id).unwrap(), newer);
    }

    /// Bank b10 live run: the judge read one Done when line as a URL check and a words check, both keeping the line's
    /// words, and the view wrote the line twice.
    #[test]
    fn one_line_read_as_two_checks_is_written_once() {
        let text = "# P\n\n- [ ] **1. Board**\n  - Done when: `GET http://127.0.0.1:4310/health` answers 200 and the page shows the note\n";
        let db = Db::open_in_memory().unwrap();
        let p = import_v1(&db, "proj", "PLAN.md", text, None).unwrap();
        let s = db::step_by_number(&db, p.id, "1").unwrap().unwrap();
        let words = "`GET http://127.0.0.1:4310/health` answers 200 and the page shows the note";
        db::check_add(&db, p.id, Some(s.id), "words", &json!({"text": words})).unwrap();
        let view = render(&db, p.id).unwrap();
        assert_eq!(view.matches("Done when:").count(), 1, "{view}");
        assert_eq!(view, text);
    }
}
