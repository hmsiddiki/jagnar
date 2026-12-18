//! Claims with proof (docs/RUNNER-V2.md sections 5e and 10b; PLAN-RUNNER-V2 step 17). A model suggests, only proof
//! decides.
//!
//! With `step_ready` the agent gives each claim it makes about its work and the proof of it: one of the step's checks,
//! a command, a URL, a read-only query, a file. After the other stages pass, a small model reads the step's goal, the
//! agent's summary, its claims, its last message and the diff, and lists every concrete claim made ("settings are
//! saved", "build released"), saying for each whether a runner could check it and which of the agent's own claims it
//! is. The model only lists; the verdict is mechanical:
//!
//! - a claim with a proof: the runner runs the proof itself, under the step's gate (`Gate`), with the check kinds of
//!   `checks.rs`. It passes or the step is not done;
//! - a checkable claim with no proof: the step is not done, and the session is told exactly which claim lacks one;
//! - a claim only a person can judge: kept as **not verified** for the end report; it never holds the step;
//! - a checkable claim with no proof that is not about the step's result (what the diff itself shows, or a fact about
//!   the setup the step did not make): kept as not verified too, with why; it never holds the step. The model's
//!   silence counts as a result, so an unmarked claim still needs its proof (tuned after the Mac live proof, where
//!   claims like "the test file has 23 lines" or "the folder is not a git repository" sent steps back again and again).
//!
//! When no model answers, the agent's own list is the list: each proof is still run, and a claim with no proof is
//! written down as not verified (nothing judged it checkable). No count limits anywhere.

use super::checks::{self, Env, Outcome};
use super::commands::{Action, Kind, Op};
use super::db::{self, Check, Event, Res, Step};
use super::grants::{Decision, Gate, Judge};
use super::handover::{self, outcome_words};
use super::loopguard;
use crate::store::Db;
use regex::Regex;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::LazyLock;

/// The list of the step's claims (who listed them, and whether a model did).
pub const LISTED_EVENT: &str = "claims_listed";
/// A claim whose proof the runner ran and saw pass.
pub const PROVED_EVENT: &str = "claim_proved";
/// A claim whose proof failed.
pub const FAILED_EVENT: &str = "claim_failed";
/// The step's claims that came without a proof, in one line: they hold nothing (step 45), and the report lists them.
pub const NO_PROOF_EVENT: &str = "claims_without_proof";
/// A claim no proof covers that only a person can judge: written in the report as not verified.
pub const NOT_VERIFIED_EVENT: &str = "claim_not_verified";
/// The runner sent the step back once, asking only for runnable proofs of its unproved results (a claim with no proof,
/// a proof the spec review saw show less than its claim). Asked once per step in a run: after it, what is still
/// unproved goes to the plan's judge to check in the code.
pub const PROOF_ASKED_EVENT: &str = "proof_asked";
/// Ends the reason of a claim the runner itself set aside as no matter for the step (one about the diff the report
/// shows, or a fact about the setup): the report does not count it as not proved.
pub const HOLDS_NOTHING: &str = "it does not hold the step";
/// The system line for the small model that lists the claims.
pub const SYSTEM: &str =
    "You list the concrete claims a coding agent makes about its work. Answer with JSON only.";
/// The kinds of proof the runner runs itself (`check` points at the step's own checks).
pub const PROOF_KINDS: &[&str] = &["check", "command", "url", "db", "file", "page"];

const OUTPUT_IN_FAILURE: usize = 1200;
const OUTPUT_KEPT: usize = 600;

/// A claim the agent gave with `step_ready`, and its proof as given.
#[derive(Clone, Debug, PartialEq)]
pub struct Given {
    pub claim: String,
    pub proof: Value,
}

/// What proves a claim, as the runner reads the agent's proof.
#[derive(Clone, Debug, PartialEq)]
pub enum Proof {
    /// No proof was given.
    None,
    /// The step's checks, which the runner ran in stage a: one by its id, or all of them.
    Checks(Option<i64>),
    /// A check kind the runner runs now (command, url, db, file, page) with its spec.
    Run { kind: String, spec: Value },
}

impl Proof {
    /// The proof in words.
    pub fn words(&self) -> String {
        let s = |spec: &Value, k: &str| spec[k].as_str().unwrap_or("").trim().to_string();
        match self {
            Proof::None => "no proof".into(),
            Proof::Checks(Some(id)) => format!("check {id}"),
            Proof::Checks(None) => "the step's checks".into(),
            Proof::Run { kind, spec } => match kind.as_str() {
                "command" | "tests" => format!("command `{}`", s(spec, "command")),
                "url" => format!(
                    "{} {}",
                    spec["method"].as_str().unwrap_or("GET").to_uppercase(),
                    s(spec, "url")
                ),
                "page" => format!("page {}", s(spec, "url")),
                "db" => format!("query `{}` on {}", s(spec, "query"), s(spec, "db")),
                "file" => format!("file {}", s(spec, "path")),
                k => k.to_string(),
            },
        }
    }
}

static CHECK_WORD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^check(?:s|_run)?\b[\s:#]*(?:id\s*)?(\d+)?").unwrap());
static METHOD: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^(GET|HEAD)\s+(https?://\S+)").unwrap());
/// A claim that one of the step's checks passes ("check 2 passed", "check #2 passes", "Check id 7 is green").
static ONE_CHECK: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bchecks?\s*(?:id\s*)?#?\s*(\d+)\b[^.;]*?\b(?:pass(?:es|ed|ing)?|succeed(?:s|ed)?|is green|are green|ok)\b").unwrap()
});
/// A claim that all of the step's checks pass ("all checks pass", "the step's checks passed", "both checks pass").
static ALL_CHECKS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:all|every|both|the step'?s|its|the)\b(?:\s+(?:of\s+the\s+)?(?:step'?s?\s+|runner'?s?\s+|own\s+|its\s+)*)checks?\b[^.;]*?\b(?:pass(?:es|ed|ing)?|succeed(?:s|ed)?|are green|is green)\b").unwrap()
});
/// A claim about the runner or the agent's own process, not the work: never asked for proof.
static ABOUT_RUNNER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\bstep_ready\b|\b(?:step|work)\s+(?:was|is|has been)\s+(?:submitted|handed (?:in|over)|marked ready|sent for (?:checks|review))\b|\bsubmitted (?:the|this) step\b|\bthe runner (?:is|was|will|now|then)\b|\b(?:waiting|awaiting) (?:for )?the runner\b|\bready for the runner\b").unwrap()
});

/// The step's checks a claim with no proof names in its words: one (by its id, else its place in the step) or all.
fn checks_named(claim: &str, results: &[(Check, Outcome)]) -> Option<Proof> {
    if results.is_empty() {
        return None;
    }
    if let Some(c) = ONE_CHECK.captures(claim) {
        let n: i64 = c[1].parse().ok()?;
        if results.iter().any(|(c, _)| c.id == n) {
            return Some(Proof::Checks(Some(n)));
        }
        return usize::try_from(n)
            .ok()
            .filter(|n| (1..=results.len()).contains(n))
            .map(|n| Proof::Checks(Some(results[n - 1].0.id)));
    }
    ALL_CHECKS.is_match(claim).then_some(Proof::Checks(None))
}

/// A claim that says a feature exists or works (a screen, page, route, report, endpoint ...): a result, whatever the
/// listing model called it, since the diff adding its code does not show it working.
static FEATURE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:screens?|pages?|routes?|tabs?|reports?|forms?|buttons?|endpoints?|dashboards?|menus?|views?|workflows?|flows?)\b|(?:^|\s)/[a-z0-9_-]+/[a-z0-9_/-]*|\b(?:works|working|implemented|built|shows|displays|returns|renders|lets)\b").unwrap()
});

/// True when a claim read as about the diff says a feature exists or works.
pub fn feature_claim(claim: &str) -> bool {
    FEATURE.is_match(claim)
}

/// A claim that says a test or check fails ("44 passed, 2 failed", "test-skeleton.php still fails", "FAIL HTTP: GET
/// /hr/me ... route_not_found"), whatever the listing model called it: the step's own word that something does not
/// pass. A dirova run set such claims aside as setup facts ("they predate this step") and accepted the step.
static FAILING: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b[1-9]\d*\s+(?:failed|failing|failures?)\b|\bFAIL(?:ED)?\b|\b(?:tests?|checks?|suites?|specs?|assertions?|[\w-]*test[\w-]*\.\w+)\b[^.;]*\b(?:fails?|failed|failing|failures?)\b|\broute_not_found\b").unwrap()
});

/// "0 failed", "no failures": no failure.
static NONE_FAILED: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:0|no|zero|none)\s+(?:failed|failing|failures?|fails)\b").unwrap()
});

/// True when a claim says a test or check fails ("0 failed" is no failure).
pub fn failure_claim(claim: &str) -> bool {
    FAILING.is_match(&NONE_FAILED.replace_all(claim, ""))
}

/// The unproved line of a check or test the step itself reported failing.
pub fn failing_line(claim: &str) -> String {
    format!("{claim} (a failing test or check the step reported: make it pass)")
}

/// The unproved line of one of the step's own checks that gave no pass or fail (an eyes check, words only).
pub fn no_result_line(check: &str) -> String {
    format!(
        "{check}: not a pass or fail; give a proof the runner can run that shows it, or say only a person can see it"
    )
}

/// True when the claim is only about the runner or the agent's own process.
fn about_runner(claim: &str) -> bool {
    ABOUT_RUNNER.is_match(claim)
}

/// Reads a proof: a string ("check", "check 3", a URL, "GET <url>", or a command) or an object with its kind
/// (`{"kind": "command", "command": "...", "contains": "..."}`, `{"kind": "db", "db": "...", "query": "..."}`, …; the
/// spec may also sit under `spec`). An error says what is wrong with it.
pub fn read_proof(v: &Value) -> Result<Proof, String> {
    match v {
        Value::Null => Ok(Proof::None),
        Value::String(t) => Ok(read_text(t)),
        Value::Number(n) => n
            .as_i64()
            .map(|id| Proof::Checks(Some(id)))
            .ok_or_else(|| format!("{n} is not a check id")),
        Value::Object(o) => {
            let spec = match o.get("spec") {
                Some(s) if s.is_object() => s.clone(),
                _ => v.clone(),
            };
            let has = |k: &str| spec[k].as_str().is_some_and(|s| !s.trim().is_empty());
            let mut kind = o
                .get("kind")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_lowercase();
            if kind.is_empty() {
                kind = if spec["check_id"].is_i64() {
                    "check"
                } else if has("command") {
                    "command"
                } else if has("query") {
                    "db"
                } else if has("url") {
                    "url"
                } else if has("path") {
                    "file"
                } else {
                    return Err(format!(
                        "say what kind of proof it is (kind: one of {})",
                        PROOF_KINDS.join(", ")
                    ));
                }
                .to_string();
            }
            let need = |keys: &[&str]| -> Result<(), String> {
                let missing: Vec<&str> = keys.iter().copied().filter(|k| !has(k)).collect();
                if missing.is_empty() {
                    Ok(())
                } else {
                    Err(format!("a {kind} proof needs {}", missing.join(" and ")))
                }
            };
            match kind.as_str() {
                "check" => Ok(Proof::Checks(
                    spec["check_id"].as_i64().or_else(|| spec["id"].as_i64()),
                )),
                "command" | "tests" => need(&["command"]).map(|_| Proof::Run {
                    kind: "command".into(),
                    spec,
                }),
                "url" | "page" => need(&["url"]).map(|_| Proof::Run { kind, spec }),
                "db" => need(&["db", "query"]).map(|_| Proof::Run { kind, spec }),
                "file" => need(&["path"]).map(|_| Proof::Run { kind, spec }),
                other => Err(format!(
                    "{other} is not a kind of proof the runner runs (one of {})",
                    PROOF_KINDS.join(", ")
                )),
            }
        }
        _ => {
            Err("a proof is a text (a check, a URL or a command) or an object with its kind".into())
        }
    }
}

fn read_text(t: &str) -> Proof {
    let t = t.trim();
    let t = t.strip_prefix("$ ").unwrap_or(t).trim();
    let t = t
        .strip_prefix('`')
        .and_then(|x| x.strip_suffix('`'))
        .unwrap_or(t)
        .trim();
    if t.is_empty() {
        return Proof::None;
    }
    if let Some(c) = CHECK_WORD.captures(t) {
        return Proof::Checks(c.get(1).and_then(|m| m.as_str().parse().ok()));
    }
    if let Some(c) = METHOD.captures(t) {
        return Proof::Run {
            kind: "url".into(),
            spec: json!({"method": c[1].to_uppercase(), "url": &c[2]}),
        };
    }
    if (t.starts_with("http://") || t.starts_with("https://")) && !t.contains(char::is_whitespace) {
        return Proof::Run {
            kind: "url".into(),
            spec: json!({"url": t}),
        };
    }
    Proof::Run {
        kind: "command".into(),
        spec: json!({"command": t}),
    }
}

/// The claims of a `step_ready` call (its `claims` argument as the tool keeps it).
pub fn given(claims: &Value) -> Vec<Given> {
    claims
        .as_array()
        .map(|a| {
            a.iter()
                .filter_map(|c| {
                    let claim = c["claim"].as_str().unwrap_or("").trim().to_string();
                    (!claim.is_empty()).then(|| Given {
                        claim,
                        proof: c.get("proof").cloned().unwrap_or(Value::Null),
                    })
                })
                .collect()
        })
        .unwrap_or_default()
}

/// What is wrong with the claims given to `step_ready` (an unreadable proof, a proof with no claim), one line each.
pub fn problems(claims: &Value) -> Vec<String> {
    let Some(a) = claims.as_array() else {
        return if claims.is_null() {
            Vec::new()
        } else {
            vec!["claims is a list of {claim, proof}".into()]
        };
    };
    let mut out = Vec::new();
    for (i, c) in a.iter().enumerate() {
        let claim = c["claim"].as_str().unwrap_or("").trim();
        if claim.is_empty() {
            out.push(format!("claims[{i}]: say the claim (claim)"));
            continue;
        }
        if let Err(e) = read_proof(c.get("proof").unwrap_or(&Value::Null)) {
            out.push(format!("the proof of \"{claim}\": {e}"));
        }
    }
    out
}

/// The newest `step_ready` of the step in this run: the summary and the claims given.
pub fn ready_of(db: &Db, run_id: &str, step_id: i64) -> Res<Option<(String, Vec<Given>)>> {
    let events: Vec<Event> = db::timeline_of_run(db, run_id)?;
    Ok(events
        .iter()
        .rev()
        .find(|e| e.step_id == Some(step_id) && e.event == "step_ready" && e.actor == "agent")
        .map(|e| (e.reason.clone(), given(&e.data["claims"]))))
}

/// What a claim is about, as the model read it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum About {
    /// What the step's work does or makes true ("settings are saved", "all tests pass"): needs its proof.
    Result,
    /// What the diff itself shows (a file or function added, a line count, a word in a changed file).
    Diff,
    /// A fact about the setup the step did not make ("the folder is not a git repository").
    Aside,
    /// About the runner or the agent's own process ("the step was submitted", "the runner is running its checks"):
    /// not a claim about the work, never asked for proof.
    Runner,
}

impl About {
    fn word(self) -> &'static str {
        match self {
            About::Result => "result",
            About::Diff => "diff",
            About::Aside => "aside",
            About::Runner => "runner",
        }
    }

    fn parse(s: &str) -> About {
        match s.trim().to_ascii_lowercase().as_str() {
            "diff" => About::Diff,
            "aside" => About::Aside,
            "runner" => About::Runner,
            _ => About::Result,
        }
    }
}

/// One model-listed claim: its words, checkable, the agent's claim number it is (0: none), what it is about.
pub type Found3 = (String, bool, usize, About);

/// One claim on the list: its words, whether the model judged it checkable (None: no model judged it), the agent's
/// claim it is (index into the given claims), and what it is about (a result unless the model said otherwise).
#[derive(Clone, Debug, PartialEq)]
pub struct Listed {
    pub claim: String,
    pub checkable: Option<bool>,
    pub given: Option<usize>,
    pub about: About,
}

/// The step's claims as listed.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Listing {
    pub claims: Vec<Listed>,
    /// Who listed them: the model, or why none did.
    pub by: String,
    /// True when a model's list was read.
    pub compared: bool,
    pub cost: f64,
}

/// The question to the small model.
pub fn prompt(
    step: &Step,
    summary: &str,
    given: &[Given],
    last: &str,
    diff_lines: &[String],
    diff_text: &str,
) -> String {
    let mut p = format!(
        "A coding agent says step {} (\"{}\") is done. List every concrete claim it makes about its work: something \
         that is true or false about the project or the world now (\"settings are saved\", \"the build was \
         released\", \"all tests pass\", \"the page shows the new field\"). Read its summary, the claims it listed, its \
         last message and the diff. Leave out plans, intentions and opinions. Include every claim the agent listed.\n\
         For each claim say:\n\
         - checkable: true when a runner could check it itself with a command, a URL, a read-only database query, a \
         file or the step's checks; false when only a person can judge it (\"the code is cleaner\", \"the text reads \
         well\");\n\
         - same_as: the number of the agent's listed claim it is, else 0;\n\
         - about: \"result\" when it says what the step's work does or makes true (behaviour, output, tests passing, \
         something saved, sent or deployed), and whenever it says a feature exists, is built, implemented or works (a \
         screen, page, route, tab, report, form, button, endpoint, command or workflow), even when the diff adds its \
         code; \"diff\" only for a fact about the code itself that the diff shows on its face (a file or function \
         was renamed or moved, how many lines or tests a file has, a word is or is not in a changed file, a module \
         format); \"aside\" when it is a fact about the setup the step did not make (\"the folder is not a \
         git repository\", \"node 22 is installed\"); \"runner\" when it is only about the runner or the agent's own \
         process (\"the step was submitted\", \"step_ready was called\", \"the runner is now running its checks\"). When \
         unsure, \"result\".\n\
         Answer with JSON only: {{\"claims\": [{{\"claim\": \"...\", \"checkable\": true, \"same_as\": 1, \
         \"about\": \"result\"}}]}}.\n\n",
        step.number, step.title
    );
    if !step.goal.is_empty() {
        p.push_str(&format!("The step's goal: {}\n", step.goal));
    }
    for (i, r) in step.requirements.iter().enumerate() {
        p.push_str(&format!("Requirement {}: {r}\n", i + 1));
    }
    p.push_str(&format!(
        "\nThe agent's summary: {}\n\nThe claims it listed:\n",
        if summary.is_empty() {
            "(none)"
        } else {
            summary
        }
    ));
    if given.is_empty() {
        p.push_str("(none)\n");
    }
    for (i, g) in given.iter().enumerate() {
        let proof = read_proof(&g.proof)
            .map(|p| p.words())
            .unwrap_or_else(|e| format!("unreadable: {e}"));
        p.push_str(&format!("{}. {} (proof: {proof})\n", i + 1, g.claim));
    }
    p.push_str(&format!(
        "\nIts last message:\n{}\n\nFiles changed in the step:\n",
        if last.trim().is_empty() {
            "(none)".to_string()
        } else {
            checks::tail(last.trim(), 4000)
        }
    ));
    if diff_lines.is_empty() {
        p.push_str("(none)\n");
    }
    for d in diff_lines {
        p.push_str(&format!("- {d}\n"));
    }
    if !diff_text.trim().is_empty() {
        p.push_str(&format!(
            "\nThe diff:\n{}\n",
            checks::tail(diff_text, super::review::DIFF_IN_PROMPT)
        ));
    }
    p
}

/// The model's list: (claim, checkable, same_as, about). None when the answer cannot be read.
pub fn parse_list(answer: &str) -> Option<Vec<Found3>> {
    let v = crate::plan::js::json_in(answer)?;
    let a = v.get("claims")?.as_array()?;
    Some(
        a.iter()
            .filter_map(|c| {
                let claim = c["claim"].as_str()?.trim().to_string();
                if claim.is_empty() {
                    return None;
                }
                // A claim the model did not mark is taken as checkable: proof decides, not the model's silence.
                let checkable = c["checkable"].as_bool().unwrap_or(true);
                let same = c["same_as"].as_u64().unwrap_or(0) as usize;
                // Not said: a result, so it needs its proof.
                let about = About::parse(c["about"].as_str().unwrap_or(""));
                Some((claim, checkable, same, about))
            })
            .collect(),
    )
}

/// The agent's claims and the model's together: every claim the agent gave, the model's judgment of whether each is
/// checkable, and every further claim the model found (matched by its number, else by its words, to one the agent
/// gave).
pub fn merge(given: &[Given], model: &[Found3]) -> Vec<Listed> {
    let mut out: Vec<Listed> = given
        .iter()
        .enumerate()
        .map(|(i, g)| Listed {
            claim: g.claim.clone(),
            checkable: None,
            given: Some(i),
            about: About::Result,
        })
        .collect();
    // The first model reading of a claim sets what it is about; a later one can only make it a result.
    let about_of = |l: &Listed, a: About| {
        if l.checkable.is_none() || a == About::Result {
            a
        } else {
            l.about
        }
    };
    for (claim, checkable, same, about) in model {
        let at = if (1..=given.len()).contains(same) {
            Some(same - 1)
        } else {
            given.iter().position(|g| same_claim(claim, &g.claim))
        };
        match at {
            Some(i) => {
                out[i].about = about_of(&out[i], *about);
                out[i].checkable = Some(out[i].checkable.unwrap_or(false) || *checkable);
            }
            None => {
                if let Some(l) = out
                    .iter_mut()
                    .find(|l| l.given.is_none() && same_claim(claim, &l.claim))
                {
                    l.about = about_of(l, *about);
                    l.checkable = Some(l.checkable.unwrap_or(false) || *checkable);
                } else {
                    out.push(Listed {
                        claim: claim.clone(),
                        checkable: Some(*checkable),
                        given: None,
                        about: *about,
                    });
                }
            }
        }
    }
    out
}

fn same_claim(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim()) || loopguard::same_approach(a, b)
}

/// Lists the step's claims: the first question of the step's checker session (`handover::Checker`; Jagnar core's free
/// models when the run's agent cannot answer). When no model answers, or its answer cannot be read, the agent's own
/// claims are the list.
pub fn list(
    chk: &handover::Checker,
    step: &Step,
    summary: &str,
    given: &[Given],
    last: &str,
    diff_lines: &[String],
    diff_text: &str,
) -> Listing {
    let own = || merge(given, &[]);
    if summary.trim().is_empty() && given.is_empty() && last.trim().is_empty() {
        return Listing {
            claims: Vec::new(),
            by: "runner (the agent said nothing to list)".into(),
            compared: false,
            cost: 0.0,
        };
    }
    let q = prompt(step, summary, given, last, diff_lines, diff_text);
    let title = format!("Runner: claims audit, step {}", step.number);
    match chk.ask(SYSTEM, &title, !diff_text.trim().is_empty(), &|_| q.clone()) {
        Ok((by, text, cost)) => match parse_list(&text) {
            Some(found) => Listing {
                claims: merge(given, &found),
                by,
                compared: true,
                cost,
            },
            None => Listing {
                claims: own(),
                by: format!("{by} (its answer could not be read)"),
                compared: false,
                cost,
            },
        },
        Err(e) => Listing {
            claims: own(),
            by: e,
            compared: false,
            cost: 0.0,
        },
    }
}

/// What the runner found for one claim.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Found {
    /// Its proof ran and passed.
    Proved,
    /// Checkable, and no proof was given: the step is not done.
    NoProof,
    /// Its proof failed (or could not be read or run): the step is not done.
    Failed,
    /// Only a person can judge it, or nothing judged it checkable: the report says not verified.
    NotVerified,
}

/// The words of the one line for a step's claims with no proof ("2 claims came without a proof; ...: "a"; "b"").
fn no_proof_words(claims: &[&str]) -> String {
    let n = claims.len();
    format!(
        "{n} claim{} came without a proof (unproved): {}",
        if n == 1 { "" } else { "s" },
        claims
            .iter()
            .map(|c| format!("\"{c}\""))
            .collect::<Vec<_>>()
            .join("; ")
    )
}

/// The step's evidence lines for its claims: one line per claim with a proof or a reason, one line for every claim
/// that came without a proof.
pub fn evidence(judged: &[Judged]) -> Vec<String> {
    let mut out: Vec<String> = judged
        .iter()
        .filter(|j| j.found != Found::NoProof)
        .map(Judged::line)
        .collect();
    let none: Vec<&str> = judged
        .iter()
        .filter(|j| j.found == Found::NoProof)
        .map(|j| j.claim.as_str())
        .collect();
    if !none.is_empty() {
        out.push(no_proof_words(&none));
    }
    out
}

/// One claim as the runner judged it.
#[derive(Clone, Debug, PartialEq)]
pub struct Judged {
    pub claim: String,
    /// The proof in words.
    pub proof: String,
    pub found: Found,
    /// What the proof printed (its tail), or why the claim was judged so.
    pub detail: String,
    /// The reading it was judged on: what it is about, and whether a model judged it checkable.
    pub about: About,
    pub checkable: Option<bool>,
}

impl Judged {
    /// Only hard evidence holds the step (step 45): a proof the runner ran and saw fail. A claim with no proof, or a
    /// proof the runner cannot run or read, goes to the report as not verified.
    pub fn holds_the_step(&self) -> bool {
        self.found == Found::Failed && !self.unrunnable()
    }

    /// Why a claim that neither passed nor holds the step was not verified, for the report.
    pub fn not_verified_why(&self) -> String {
        match self.found {
            Found::NoProof => "no proof given".into(),
            _ => self.why().to_string(),
        }
    }

    /// The line sent back to the session (for a claim that holds the step) or kept as evidence.
    pub fn line(&self) -> String {
        match self.found {
            Found::Proved => format!(
                "claim \"{}\": proved by {} ({})",
                self.claim,
                self.proof,
                first_line(&self.detail)
            ),
            Found::NoProof => format!("claim \"{}\": no proof given (unproved)", self.claim),
            // What the proof showed opens the line too, so a failure that changes reads as changed (the loop guard
            // fingerprints a stage's first line).
            Found::Failed => format!(
                "claim \"{}\": its proof ({}) failed: {}\n{}",
                self.claim,
                self.proof,
                first_line(&self.detail),
                checks::tail(&self.detail, OUTPUT_IN_FAILURE)
            ),
            Found::NotVerified => {
                format!("claim \"{}\": not verified ({})", self.claim, self.why())
            }
        }
    }

    /// The first line of the detail: why, in a line.
    pub fn why(&self) -> &str {
        first_line(&self.detail)
    }

    /// True when its proof failed because the runner cannot run or read it (not because it ran and showed a fault).
    pub fn unrunnable(&self) -> bool {
        self.found == Found::Failed
            && ([CANNOT_RUN, CANNOT_READ, NO_RUNNABLE_CHECK]
                .iter()
                .any(|p| self.detail.starts_with(p))
                || first_line(&self.detail).ends_with(NOT_A_CHECK))
    }
}

const CANNOT_RUN: &str = "the runner cannot run it: ";
const CANNOT_READ: &str = "the runner cannot read this proof: ";
const NO_RUNNABLE_CHECK: &str = "this step has no check the runner can run";
const NOT_A_CHECK: &str = " is not one of this step's checks";

/// A claim as an earlier round of the same step in this run judged it (from the timeline).
#[derive(Clone, Debug, PartialEq)]
pub struct Earlier {
    pub claim: String,
    pub proof: String,
    pub found: String,
    pub detail: String,
    pub about: Option<About>,
    pub checkable: Option<bool>,
}

/// The claims earlier rounds of this step judged in this run, oldest first.
pub fn earlier(db: &Db, run_id: &str, step_id: i64) -> Res<Vec<Earlier>> {
    Ok(db::timeline_of_run(db, run_id)?
        .into_iter()
        .filter(|e| {
            e.step_id == Some(step_id)
                && e.actor == "runner"
                && [
                    PROVED_EVENT,
                    FAILED_EVENT,
                    NOT_VERIFIED_EVENT,
                    NO_PROOF_EVENT,
                ]
                .contains(&e.event.as_str())
        })
        .flat_map(|e| {
            let read = |d: &Value, found: Option<&str>| {
                let t = |k: &str| d[k].as_str().unwrap_or("").to_string();
                Earlier {
                    claim: t("claim"),
                    proof: t("proof"),
                    found: found.map(str::to_string).unwrap_or_else(|| t("found")),
                    detail: t("detail"),
                    about: d["about"].as_str().map(About::parse),
                    checkable: d["checkable"].as_bool(),
                }
            };
            if e.event == NO_PROOF_EVENT {
                e.data["claims"]
                    .as_array()
                    .into_iter()
                    .flatten()
                    .map(|c| read(c, Some("no_proof")))
                    .collect::<Vec<_>>()
            } else {
                vec![read(&e.data, None)]
            }
        })
        .collect())
}

/// A claim judged in an earlier round keeps the reading it had first (what it is about, whether it is checkable), so
/// the same claim is not read one way in one round and another way in the next.
pub fn hold_readings(listed: &mut [Listed], earlier: &[Earlier]) {
    for l in listed.iter_mut() {
        if let Some(e) = earlier
            .iter()
            .find(|e| e.about.is_some() && same_claim(&e.claim, &l.claim))
        {
            l.about = e.about.unwrap_or(l.about);
            if e.checkable.is_some() {
                l.checkable = e.checkable;
            }
        }
    }
}

/// A proof the runner cannot run, already sent back once for the same cause, is not sent back again: the claim is
/// kept as not verified with that cause and does not hold the step.
pub fn said_once(judged: &mut [Judged], earlier: &[Earlier]) {
    for j in judged.iter_mut().filter(|j| j.unrunnable()) {
        let why = first_line(&j.detail).to_string();
        let told = earlier.iter().any(|e| {
            e.found == "proof_failed"
                && e.proof == j.proof
                && first_line(&e.detail) == why
                && same_claim(&e.claim, &j.claim)
        });
        if told {
            j.found = Found::NotVerified;
            j.detail = format!(
                "the runner already said it cannot check this proof ({why}); kept as not verified"
            );
        }
    }
}

/// The parts of a claim it quotes (`code` or "words"), at least two characters each.
fn quoted(claim: &str) -> Vec<String> {
    static QUOTE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"`([^`]{2,})`|"([^"]{2,})"|“([^”]{2,})”"#).unwrap());
    QUOTE
        .captures_iter(claim)
        .filter_map(|c| {
            c.iter()
                .skip(1)
                .flatten()
                .next()
                .map(|m| m.as_str().to_string())
        })
        .collect()
}

fn first_line(t: &str) -> &str {
    t.lines()
        .map(str::trim)
        .find(|l| !l.is_empty())
        .unwrap_or("")
}

/// The gate's word on running a proof.
fn allowed(gate: &mut Gate, kind: &str, spec: &Value, reader: Option<&dyn Judge>) -> Decision {
    let s = |k: &str| spec[k].as_str().unwrap_or("").trim().to_string();
    let read = |kind: Kind, target: String| Op {
        kind,
        target,
        action: Action::Read,
        host: None,
    };
    match kind {
        "command" | "tests" => gate.command(&s("command"), reader),
        "url" | "page" => {
            let u = s("url");
            gate.ops(&[read(Kind::Url, u.clone())], &u)
        }
        "db" => {
            let d = s("db");
            gate.ops(&[read(Kind::Database, d.clone())], &d)
        }
        "file" => {
            let p = s("path");
            gate.ops(&[read(Kind::Path, p.clone())], &p)
        }
        k => Decision::Never(format!("{k} is not a kind of proof the runner runs")),
    }
}

/// Judges every listed claim: runs each proof itself (the step's checks from stage a, or a command, URL, query, file
/// or page under the step's gate), and decides mechanically. `results` are the step's checks as stage a ran them.
#[allow(clippy::too_many_arguments)]
pub fn judge(
    db: &Db,
    step: &Step,
    root: &Path,
    results: &[(Check, Outcome)],
    env: &mut Env,
    given: &[Given],
    listed: &[Listed],
    held: &str,
    reader: Option<&dyn Judge>,
) -> Res<Vec<Judged>> {
    let plan = db::plan_get(db, step.plan_id)?;
    let mut gate = Gate::for_step(
        db,
        step.plan_id,
        Some(step.id),
        root,
        &root.join(&plan.file),
    )?;
    let mut out = Vec::new();
    for l in listed {
        let raw = l
            .given
            .and_then(|i| given.get(i))
            .map(|g| g.proof.clone())
            .unwrap_or(Value::Null);
        // A feature claim read as about the diff is a result: the diff adding its code does not show it working.
        let about = if l.about == About::Diff && feature_claim(&l.claim) {
            About::Result
        } else {
            l.about
        };
        let l = &Listed { about, ..l.clone() };
        let j = |proof: String, found: Found, detail: String| Judged {
            claim: l.claim.clone(),
            proof,
            found,
            detail,
            about: l.about,
            checkable: l.checkable,
        };
        let proof = match read_proof(&raw) {
            // A claim about the runner or the agent's own process is no claim about the work: not judged.
            Ok(Proof::None) if l.about == About::Runner || about_runner(&l.claim) => continue,
            // A claim that names the step's checks is proved by them as stage a ran them.
            Ok(Proof::None) => checks_named(&l.claim, results).unwrap_or(Proof::None),
            Ok(p) => p,
            Err(e) => {
                out.push(j(
                    raw.to_string(),
                    Found::Failed,
                    format!("{CANNOT_READ}{e}"),
                ));
                continue;
            }
        };
        let words = proof.words();
        out.push(match proof {
            Proof::None => match l.checkable {
                // A claim about the diff that quotes what it shows: the held diff proves it when every quote is in it.
                Some(true) | None
                    if l.about == About::Diff
                        && !quoted(&l.claim).is_empty()
                        && quoted(&l.claim).iter().all(|q| held.contains(q.as_str())) =>
                {
                    j(
                        "the held diff".into(),
                        Found::Proved,
                        format!("the held diff shows {}", quoted(&l.claim).iter().map(|q| format!("`{q}`")).collect::<Vec<_>>().join(", ")),
                    )
                }
                Some(true) if l.about == About::Diff => j(
                    words,
                    Found::NotVerified,
                    format!("about the diff itself, which the report shows; {HOLDS_NOTHING}"),
                ),
                Some(true) if l.about == About::Aside => j(
                    words,
                    Found::NotVerified,
                    format!("a fact about the setup, not the step's work; {HOLDS_NOTHING}"),
                ),
                Some(true) => j(words, Found::NoProof, String::new()),
                Some(false) => j(words, Found::NotVerified, "only a person can judge it; no proof the runner can run".into()),
                None => j(words, Found::NotVerified, "no proof given, and no model judged whether it can be checked".into()),
            },
            Proof::Checks(Some(id)) => match results.iter().find(|(c, _)| c.id == id).or_else(|| {
                // Not an id of this step's checks: its place in the step ("check 2" of three).
                usize::try_from(id).ok().filter(|n| (1..=results.len()).contains(n)).map(|n| &results[n - 1])
            }) {
                None => j(words, Found::Failed, format!("check {id}{NOT_A_CHECK}")),
                Some((c, o)) => match o.ok {
                    Some(true) => j(words, Found::Proved, outcome_words(c, o)),
                    Some(false) => j(words, Found::Failed, format!("{}\n{}", outcome_words(c, o), o.output)),
                    None => j(words, Found::NotVerified, format!("{} (it needs a person)", outcome_words(c, o))),
                },
            },
            Proof::Checks(None) => {
                let passed: Vec<String> =
                    results.iter().filter(|(_, o)| o.ok == Some(true)).map(|(c, o)| outcome_words(c, o)).collect();
                if passed.is_empty() {
                    j(
                        words,
                        Found::Failed,
                        format!("{NO_RUNNABLE_CHECK}; give a command, a URL or a read-only query instead"),
                    )
                } else if results.iter().any(|(_, o)| o.ok == Some(false)) {
                    j(words, Found::Failed, "not every check of the step passes".into())
                } else {
                    j(words, Found::Proved, passed.join("; "))
                }
            }
            Proof::Run { kind, spec } => {
                let said = allowed(&mut gate, &kind, &spec, reader);
                if !said.allowed() {
                    j(words, Found::Failed, format!("{CANNOT_RUN}{}", said.message()))
                } else {
                    let o = checks::run_spec(&kind, &spec, env);
                    let output = checks::hide(&o.output, &env.vars);
                    match o.ok {
                        Some(true) => j(words, Found::Proved, checks::tail(&output, OUTPUT_KEPT)),
                        Some(false) => j(words, Found::Failed, output),
                        None => j(words, Found::NotVerified, checks::tail(&output, OUTPUT_KEPT)),
                    }
                }
            }
        });
    }
    Ok(out)
}

/// True when the runner already asked this step for runnable proofs in this run.
pub fn proof_asked(db: &Db, run_id: &str, step_id: i64) -> Res<bool> {
    Ok(db::timeline_of_run(db, run_id)?
        .iter()
        .any(|e| e.step_id == Some(step_id) && e.actor == "runner" && e.event == PROOF_ASKED_EVENT))
}

/// What the step is sent back with when it is asked for proofs: one line per unproved item, then what to do. Not a
/// redo: only a proof the runner can run.
pub fn proof_request(unproved: &[String]) -> Vec<String> {
    let mut out: Vec<String> = unproved.iter().map(|u| format!("unproved: {u}")).collect();
    out.push(
        "Do not redo the work. Call step_ready again with these claims, each with a proof the runner can run itself \
         that shows it working: a command, a URL (the page or route itself), a read-only db query, or a file. A test \
         or check reported failing: make only that one pass and give its command as the proof. When only a person \
         can see it, say so in the claim and give no proof: it goes to the owner's report as not proved. You are \
         asked this once."
            .into(),
    );
    out
}

/// Writes the audit into the run's timeline: the list (who listed it), then one line per claim.
pub fn record(
    db: &Db,
    plan_id: i64,
    run_id: &str,
    step: &Step,
    listing: &Listing,
    judged: &[Judged],
) -> Res<()> {
    let add = |event: &str, reason: &str, data: Value| {
        db::timeline_add(
            db,
            plan_id,
            Some(run_id),
            Some(step.id),
            "runner",
            event,
            reason,
            &data,
        )
        .map(|_| ())
    };
    let how = if listing.compared {
        format!("listed by {}", listing.by)
    } else {
        format!("the agent's own list ({})", listing.by)
    };
    let names: Vec<&str> = listing.claims.iter().map(|c| c.claim.as_str()).collect();
    // Claims about the runner itself are listed but not judged.
    let runner: Vec<&str> = names
        .iter()
        .copied()
        .filter(|n| !judged.iter().any(|j| j.claim == *n))
        .collect();
    let aside = if runner.is_empty() {
        String::new()
    } else {
        format!(" ({} about the runner itself, not judged)", runner.len())
    };
    add(
        LISTED_EVENT,
        &format!("step {}: {} claims, {how}{aside}", step.number, names.len()),
        json!({"claims": names, "by": listing.by, "compared": listing.compared, "cost_usd": listing.cost, "about_runner": runner}),
    )?;
    // Claims with no proof hold nothing: one line for all of them, each claim's reading kept for later rounds.
    let none: Vec<&Judged> = judged
        .iter()
        .filter(|c| c.found == Found::NoProof)
        .collect();
    if !none.is_empty() {
        let names: Vec<&str> = none.iter().map(|c| c.claim.as_str()).collect();
        add(
            NO_PROOF_EVENT,
            &format!("step {}: {}", step.number, no_proof_words(&names)),
            json!({"claims": none.iter().map(|c| json!({"claim": c.claim, "about": c.about.word(), "checkable": c.checkable})).collect::<Vec<_>>()}),
        )?;
    }
    for c in judged.iter().filter(|c| c.found != Found::NoProof) {
        let event = match c.found {
            Found::Proved => PROVED_EVENT,
            Found::NoProof | Found::Failed => FAILED_EVENT,
            Found::NotVerified => NOT_VERIFIED_EVENT,
        };
        let found = match c.found {
            Found::Proved => "proved",
            Found::NoProof => "no_proof",
            Found::Failed => "proof_failed",
            Found::NotVerified => "not_verified",
        };
        add(
            event,
            first_line(&c.line()),
            json!({"claim": c.claim, "proof": c.proof, "found": found, "detail": checks::tail(&c.detail, OUTPUT_KEPT), "about": c.about.word(), "checkable": c.checkable}),
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "claims_tests.rs"]
mod tests;
