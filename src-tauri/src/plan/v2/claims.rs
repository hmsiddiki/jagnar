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
use crate::plan::env::RunEnv;
use crate::plan::turn::TurnSetup;
use crate::store::Db;
use regex::Regex;
use serde_json::{Value, json};
use std::path::Path;
use std::sync::LazyLock;

/// The list of the step's claims (who listed them, and whether a model did).
pub const LISTED_EVENT: &str = "claims_listed";
/// A claim whose proof the runner ran and saw pass.
pub const PROVED_EVENT: &str = "claim_proved";
/// A checkable claim with no proof, or with a proof that failed: the step is not done.
pub const FAILED_EVENT: &str = "claim_failed";
/// A claim no proof covers that only a person can judge: written in the report as not verified.
pub const NOT_VERIFIED_EVENT: &str = "claim_not_verified";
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
}

impl About {
    fn parse(s: &str) -> About {
        match s.trim().to_ascii_lowercase().as_str() {
            "diff" => About::Diff,
            "aside" => About::Aside,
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
         something saved, sent or deployed); \"diff\" when it only says what the diff itself shows (a file or \
         function was added or changed, how many lines or tests a file has, a word is or is not in a changed file, \
         a module format); \"aside\" when it is a fact about the setup the step did not make (\"the folder is not a \
         git repository\", \"node 22 is installed\"). When unsure, \"result\".\n\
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
        p.push_str(&format!("\nThe diff:\n{}\n", checks::tail(diff_text, 6000)));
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

/// Lists the step's claims: the small model on the run's agent (Jagnar core's free models when it cannot answer).
/// When no model answers, or its answer cannot be read, the agent's own claims are the list.
#[allow(clippy::too_many_arguments)]
pub fn list(
    env: &dyn RunEnv,
    setup: &TurnSetup,
    model: &str,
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
    match handover::ask_small(env, setup, model, SYSTEM, &title, &q) {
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

/// One claim as the runner judged it.
#[derive(Clone, Debug, PartialEq)]
pub struct Judged {
    pub claim: String,
    /// The proof in words.
    pub proof: String,
    pub found: Found,
    /// What the proof printed (its tail), or why the claim was judged so.
    pub detail: String,
}

impl Judged {
    pub fn holds_the_step(&self) -> bool {
        matches!(self.found, Found::NoProof | Found::Failed)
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
            Found::NoProof => format!(
                "claim \"{}\" has no proof: give one the runner can run with step_ready (a check id, a command, a URL, \
                 a read-only query or a file), or take the claim back if it is not true",
                self.claim
            ),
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
        let j = |proof: String, found: Found, detail: String| Judged {
            claim: l.claim.clone(),
            proof,
            found,
            detail,
        };
        let proof = match read_proof(&raw) {
            Ok(p) => p,
            Err(e) => {
                out.push(j(
                    raw.to_string(),
                    Found::Failed,
                    format!("the runner cannot read this proof: {e}"),
                ));
                continue;
            }
        };
        let words = proof.words();
        out.push(match proof {
            Proof::None => match l.checkable {
                Some(true) if l.about == About::Diff => j(
                    words,
                    Found::NotVerified,
                    "about the diff itself, which the report shows; it does not hold the step".into(),
                ),
                Some(true) if l.about == About::Aside => j(
                    words,
                    Found::NotVerified,
                    "a fact about the setup, not the step's work; it does not hold the step".into(),
                ),
                Some(true) => j(words, Found::NoProof, String::new()),
                Some(false) => j(words, Found::NotVerified, "only a person can judge it; no proof the runner can run".into()),
                None => j(words, Found::NotVerified, "no proof given, and no model judged whether it can be checked".into()),
            },
            Proof::Checks(Some(id)) => match results.iter().find(|(c, _)| c.id == id) {
                None => j(words, Found::Failed, format!("check {id} is not one of this step's checks")),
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
                        "this step has no check the runner can run; give a command, a URL or a read-only query instead"
                            .into(),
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
                    j(words, Found::Failed, format!("the runner cannot run it: {}", said.message()))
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
    add(
        LISTED_EVENT,
        &format!("step {}: {} claims, {how}", step.number, names.len()),
        json!({"claims": names, "by": listing.by, "compared": listing.compared, "cost_usd": listing.cost}),
    )?;
    for c in judged {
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
            json!({"claim": c.claim, "proof": c.proof, "found": found, "detail": checks::tail(&c.detail, OUTPUT_KEPT)}),
        )?;
    }
    Ok(())
}

#[cfg(test)]
#[path = "claims_tests.rs"]
mod tests;
