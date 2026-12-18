//! The judge sees a mechanical gate before it fails a step (owner 2026-12-16: "why the judge is there then"). The
//! step's checks, red proof, secret scan, static checks and the whole project are run by the runner; when one fails,
//! the plan's judge reads the failure with the step's case before the step is sent back: a false alarm it names (its
//! reason on the timeline and in the report) clears the gate and the step goes on; a real one goes back to the step
//! with the judge's words. Seen 2026-12-16 on the Windows PC: the secret scan failed four finished steps on an OAuth
//! token address and a settings name, the judge called them false positives, nothing could clear the scan, and the
//! owner got four questions.
//!
//! Only an unmistakable real key fails without the judge (a private key block, a cloud or payment key, a token with
//! its provider's prefix, the project's own secret values). The red proof goes to the judge when the same failure
//! comes back after a send-back (a first failure is the step's work not finished yet); the scanners' gates (secrets,
//! static, whole project) go every time. The step's own checks are the plan's measure of done and hold by themselves:
//! a wrong check is a plan change, which the doctor proposes and the judge reads. A false alarm the judge cleared for
//! the step is not asked again while the same failure repeats.

use super::db::{self, Res};
use super::static_scan::Secret;
use crate::store::Db;
use serde_json::json;

/// The timeline line of a gate the judge ruled on.
pub const RULED_EVENT: &str = "gate_ruled";

/// The judge's question kind (its log, the report's "Decided by the judge").
pub const KIND: &str = "gate";

/// Kinds the secret scan finds that are real keys beyond doubt: they fail the step without the judge.
const HARD_SECRETS: &[&str] = &[
    "private key",
    "AWS access key",
    "GitHub token",
    "Slack token",
    "Stripe live key",
    "model API key",
];

/// A secret kind no judge clears.
pub fn hard_secret(s: &Secret) -> bool {
    HARD_SECRETS.contains(&s.kind.as_str()) || s.kind.starts_with("the project's secret ")
}

/// Gates the judge sees on every failure (scanners, which can be wrong about a step); the red proof only when the same
/// failure came back after a send-back.
pub fn every_time(stage: &str) -> bool {
    matches!(
        stage,
        "secrets" | "static" | "whole_project" | "earlier_steps"
    )
}

/// What tells one gate failure from another (to see it repeat and to keep a cleared ruling): the stage and its sorted
/// items, without output that changes from try to try.
pub fn key(stage: &str, items: &[String]) -> String {
    let mut v: Vec<&str> = items.iter().map(|s| s.trim()).collect();
    v.sort_unstable();
    v.dedup();
    format!("{stage}: {}", v.join(" | "))
}

/// The secret scan's items for the key: file, kind and hint (a line number moves when the file is edited above it).
pub fn secret_items(found: &[Secret]) -> Vec<String> {
    found
        .iter()
        .map(|s| format!("{} {} {}", s.file, s.kind, s.hint))
        .collect()
}

/// The gate's name as the judge and the owner read it.
pub fn name(stage: &str) -> &'static str {
    match stage {
        "red_proof" => "the red proof (the step's tests fail without its change)",
        "secrets" => "the secret scan",
        "static" => "the static checks",
        "whole_project" => "the whole project's tests against the clean start",
        "earlier_steps" => "the done steps' own checks, run again after this step",
        _ => "a runner check",
    }
}

/// The question for the plan's judge.
pub fn question(step_number: &str, stage: &str) -> String {
    format!(
        "{} failed step {step_number}; the failure is in the evidence. The runner ran this gate mechanically and it can \
         be wrong about this step: a pattern that is no secret (an address, a setting's name), a file the step never \
         wrote, a check or test that is broken or measures something else, a failure that was there before the step. \
         Read the failure against the step's case and the files, then answer: \"decided\" when it is a false alarm for \
         this step (say in \"why\" exactly why, it is kept on the timeline and in the owner's report; the gate is \
         cleared and the step goes on), \"send_back\" when it is real (what the step's agent must change, and the \
         file, line or output it rests on), or \"ask_owner\" only when neither the step's agent nor you can settle it.",
        name(stage)
    )
}

/// The newest ruling that cleared this same failure for the step in this run (its reason), if any.
pub fn cleared_before(db: &Db, run_id: &str, step_id: i64, key: &str) -> Res<Option<String>> {
    Ok(db::timeline_of_run(db, run_id)?
        .into_iter()
        .rev()
        .find(|e| {
            e.step_id == Some(step_id)
                && e.event == RULED_EVENT
                && e.data["key"].as_str() == Some(key)
        })
        .filter(|e| e.data["cleared"].as_bool() == Some(true))
        .map(|e| e.data["why"].as_str().unwrap_or("").to_string()))
}

/// Whether the step's last failed check in this run failed on this same gate failure (the step was sent back for it
/// and it came back).
pub fn repeats(db: &Db, run_id: &str, step_id: i64, key: &str) -> Res<bool> {
    Ok(db::timeline_of_run(db, run_id)?
        .into_iter()
        .rev()
        .find(|e| e.step_id == Some(step_id) && e.event == "not_yet")
        .is_some_and(|e| e.data["gate_key"].as_str() == Some(key)))
}

/// The ruling's timeline data.
pub fn ruled_data(
    stage: &str,
    key: &str,
    cleared: bool,
    verdict: &str,
    why: &str,
) -> serde_json::Value {
    json!({"stage": stage, "key": key, "cleared": cleared, "verdict": verdict, "why": why})
}

#[cfg(test)]
mod tests {
    use super::*;

    fn secret(kind: &str) -> Secret {
        Secret {
            file: "a.php".into(),
            line: 1,
            kind: kind.into(),
            hint: "abcd… (20 chars)".into(),
        }
    }

    #[test]
    fn only_unmistakable_keys_skip_the_judge() {
        for k in [
            "private key",
            "AWS access key",
            "Stripe live key",
            "the project's secret DB_PASS",
        ] {
            assert!(hard_secret(&secret(k)), "{k}");
        }
        for k in [
            "token value",
            "secret value",
            "password value",
            "Google API key",
            "JSON web token",
        ] {
            assert!(!hard_secret(&secret(k)), "{k}");
        }
    }

    #[test]
    fn the_key_ignores_order_and_repeats() {
        let a = key("static", &["b".into(), "a".into(), "a".into()]);
        assert_eq!(a, key("static", &[" a".into(), "b".into()]));
        assert_ne!(a, key("secrets", &["a".into(), "b".into()]));
        assert!(every_time("secrets") && every_time("static") && every_time("whole_project"));
        assert!(!every_time("checks") && !every_time("red_proof"));
    }
}

#[cfg(test)]
#[path = "gate_tests.rs"]
mod run_tests;
