//! The runner's tools for a step session (docs/RUNNER-V2.md section 4): the only way a step reports. Served as an MCP
//! server (`jagnar --mcp-run <project folder> --db <database> --run <run id> --step <step id> [--session <id>]`),
//! on the same JSON-RPC as Jagnar's other servers (mcp.rs). The agent cannot mark a step done: `step_ready` hands it
//! to the runner, which checks it itself.

use super::checks::{self, Env};
use super::commands::{self, Action, Kind, Op};
use super::db::{self, Res};
use super::grants::{Decision, Gate};
use super::view::check_words;
use super::{blockers, claims, doctor, loopguard, startform};
use crate::mcp::{Tools, text_result};
use crate::store::Db;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// How the answer to a step_ready the runner took starts: a turn that saw it no longer waits for the agent's background
/// commands, as the step is with the runner now (F28).
pub const READY_TAKEN: &str = "The runner checks the step now:";

pub const SERVER_NAME: &str = "jagnar-run";

const INSTRUCTIONS: &str = "The runner's tools for this plan step. Start with step_get: the brief, the step's \
contract, its checks and grants, the settled facts and the last handover's next action, then a list of the rest \
(the full handover, all facts, your index slice), each step_get(section=...) away; notes_get reads the plan's notes \
(earlier steps' changes, checks, decisions and handovers) one part at a time. Work towards the step's checks (check_run runs one now). \
Name your approach with approach_name (fresh eyes must, before anything else; an approach already tried is refused). \
The doctor writes its diagnosis with diagnosis_write, with the evidence the runner checks itself. Write what later \
steps must know with fact_add. A choice the brief does not settle and that can be undone is yours: decide it, record \
it with fact_add (kind decision, with why) and go on; it is listed for the owner in the run's report. When you are \
unsure and nothing settles it, ask the plan's judge with ask_judge and end your turn: its answer comes next. Before \
using a library's API, check its current docs with docs_lookup. When something is outside the grants, ask with \
grant_request and go on with other work. step_blocked is only for a secret, money, an action outside the plan's \
world that cannot be undone (a grant, or what only the owner's hands can do) or a change to the agreed design, and \
only after looking it up, using what is granted and trying another way within the grants. When you think the step is \
done, call step_ready with each claim and its proof (\"check\" or \"check <id>\", a command, a URL, or {kind, ...} \
for a read-only db query or a file): the runner runs every proof itself and checks the step; you cannot mark it \
done. Claim what the work does (behaviour, output, tests passing), few and whole, each with a proof, best one of the \
step's checks; the runner already has the diff, so do not claim what files, lines or names it shows, nor facts about \
the setup. Inline code (node -e, python -c and the like) is no proof the runner can run without a grant: prove \
behaviour with a test in the project and a command that runs it.";

/// The blocker kinds a step may raise (section 8).
pub const BLOCKER_KINDS: &[&str] = blockers::KINDS;
/// The timeline line when a step's agent asks the plan's judge (step 49): `ask_judge`, or a decision or stuck blocker
/// (not the owner's to settle). The runner asks the judge when the turn ends and passes its answer into the session.
pub const JUDGE_ASKED_EVENT: &str = "judge_asked";
/// The judge's question kind for a command part the gate cannot read (step 49b): may it run here?
pub const GRANT_PROGRAM: &str = "grant_program";
/// What the agent is told when its question went to the judge.
const JUDGE_WAIT: &str = "Your question is with the plan's judge. End your turn now (no more tool calls); the judge's \
answer, with its reasons, comes as the next message in this session, and you go on from it.";
/// The fact kind of a choice the step made for the owner, with its reason (section 10b, "Decide, record, go on").
pub const DECISION_KIND: &str = "decision";
/// What every step session is told about choices and questions (the step's first message, the chat's attempt).
pub const DECIDE_RULE: &str = "A choice the brief does not settle and that can be undone is yours: decide it, record \
it with fact_add (kind decision, with why) and go on; the run's report lists it for the owner. When you are unsure and \
nothing settles it, ask the plan's judge (ask_judge), then end your turn. step_blocked is only for a secret, money, \
an action outside the plan's world that cannot be undone (a grant, or what only the owner's hands can do) or a \
change to the agreed design.";

/// What every step session is told about test data (a dirova run's test scripts deleted companies that 875 invoices
/// pointed to): tests keep to the records they made.
pub const TEST_DATA_RULE: &str = "Test scripts create their own records and remove only what they created; never \
delete or alter shared or existing records.";

fn text_of(detail: &Value, k: &str) -> String {
    detail[k].as_str().unwrap_or("").trim().to_string()
}

/// What a blocker's kind needs, typed (`blockers.rs`), from step_blocked's arguments: a grant's target and action, a
/// decision's options, a proposal, the guided steps. A decision's answers are its options; other kinds offer their own
/// answers, and the agent's are kept as suggestions.
pub fn blocker_detail(kind: &str, args: &Value) -> Value {
    let mut detail = serde_json::Map::new();
    for k in [
        "target_kind",
        "target",
        "action",
        "host",
        "name",
        "proposal",
        "replaces",
        "why",
        "steps",
        "asks",
    ] {
        if !s(args, k).is_empty() {
            detail.insert(k.to_string(), args[k].clone());
        }
    }
    let given = if args["options"].is_array() {
        args["options"].clone()
    } else {
        args["answers"].clone()
    };
    if given.is_array() {
        detail.insert(
            if kind == "decision" {
                "options"
            } else {
                "suggested"
            }
            .to_string(),
            given,
        );
    }
    // An owner action the chat's screen hands could do while the owner is there offers to do it (step 20).
    if kind == "owner_action" && args["screen"].as_bool() == Some(true) {
        detail.insert("screen".to_string(), Value::Bool(true));
    }
    Value::Object(detail)
}

/// The text a decision is kept as: what was decided for the owner, and why.
pub fn decision_text(choice: &str, why: &str) -> String {
    format!("decided for you: {choice}, because {why}")
}

/// The handover's parts (section 7), as `handover_write` takes them.
pub const HANDOVER_PARTS: &[(&str, &str)] = &[
    ("goal_check", "Goal check"),
    ("done_so_far", "Done so far"),
    ("in_progress", "In progress"),
    ("decisions", "Decisions"),
    ("tried_and_failed", "Tried and failed"),
    ("traps", "Traps"),
    ("next_action", "Next action"),
    ("open_questions", "Open questions"),
];

/// Where current documentation comes from.
pub trait DocsSource {
    /// The docs for `library` (and a topic within it): where they came from, and the text.
    fn lookup(&self, library: &str, topic: &str) -> Result<(String, String), String>;
}

/// Who does a screen or browser job for a step agent (lanes plan step 11a): the screen loop with a small model.
pub trait ScreenDoer {
    /// Does the job (`browser`: in Jagnar's own headless browser, else on the screen) and gives its answer as text.
    fn run(&self, browser: bool, job: &str) -> Result<String, String>;
}

/// The screen loop (`screen_loop.rs`) with the owner's chosen screen reader, or a small model when none is chosen.
pub struct LoopDoer {
    pub db: Db,
    pub master: Option<PathBuf>,
    pub plan_id: i64,
}

impl ScreenDoer for LoopDoer {
    fn run(&self, browser: bool, job: &str) -> Result<String, String> {
        use crate::screen_loop as sl;
        let data = self
            .master
            .clone()
            .ok_or("No data folder for the screen loop.")?;
        let voice =
            crate::voice::settings_of(&crate::settings::get_all(&self.db).unwrap_or_default());
        let choice = voice["screen_reader"].as_str().unwrap_or("");
        let args = if let Some(m) = choice.strip_prefix("local:") {
            json!({"via": "local", "model": m})
        } else if let Some(m) = choice.strip_prefix("claude:") {
            json!({"via": "claude", "model": m})
        } else {
            json!({"via": "claude", "model": SMALL_MODEL})
        };
        let thinker = sl::Thinker::from_args(&args)?;
        let screen: sl::ScreenFn = if browser {
            crate::browser_hands::screen(crate::browser_hands::profile_for(
                &data,
                &format!("run-{}", self.plan_id),
            ))
        } else {
            Box::new(crate::screen::run)
        };
        let hands = sl::Hands {
            screen,
            speak: Box::new(|_, _| {}),
            tell: Box::new(|_| {}),
            admin_on: Box::new(|| Err("A run does not turn on administrator windows.".into())),
            ended: Box::new(|_| {}),
        };
        let sign_ins: Vec<String> = crate::skills::logins()
            .iter()
            .filter_map(|l| l["site"].as_str().map(str::to_string))
            .collect();
        let language = voice["speak_lang"].as_str().unwrap_or("");
        Ok(sl::do_for_agent(
            &data,
            job,
            language,
            &thinker,
            &hands,
            sign_ins,
            Box::new(|| false),
        ))
    }
}

/// The model a screen or browser job uses when the owner chose none.
const SMALL_MODEL: &str = "haiku";

/// Context7's public service first; the owner's web search (through the master) when that has nothing.
pub struct Docs {
    pub master: Option<PathBuf>,
}

impl Docs {
    fn context7(library: &str, topic: &str) -> Result<String, String> {
        let agent: ureq::Agent = ureq::Agent::config_builder()
            .timeout_global(Some(std::time::Duration::from_secs(15)))
            .http_status_as_error(false)
            .build()
            .into();
        let mut r = agent
            .get("https://context7.com/api/v1/search")
            .query("query", library)
            .call()
            .map_err(|e| e.to_string())?;
        let body = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
        let found: Value = serde_json::from_str(&body).map_err(|e| e.to_string())?;
        let id = found["results"][0]["id"]
            .as_str()
            .ok_or("Context7 knows no such library")?
            .to_string();
        let mut q = agent
            .get(format!("https://context7.com/api/v1{id}"))
            .query("type", "txt")
            .query("tokens", "4000");
        if !topic.trim().is_empty() {
            q = q.query("topic", topic);
        }
        let mut r = q.call().map_err(|e| e.to_string())?;
        let text = r.body_mut().read_to_string().map_err(|e| e.to_string())?;
        if text.trim().is_empty() {
            return Err("Context7 gave no text".into());
        }
        Ok(text)
    }
}

impl DocsSource for Docs {
    fn lookup(&self, library: &str, topic: &str) -> Result<(String, String), String> {
        match Docs::context7(library, topic) {
            Ok(t) => Ok(("Context7".into(), t)),
            Err(c7) => {
                let dir = self.master.as_ref().ok_or(format!(
                    "no docs found (Context7: {c7}; no web search here)"
                ))?;
                let query = format!("{library} {topic} documentation");
                let v = crate::master::service_call(
                    dir,
                    "voice_search",
                    json!({"query": query.trim()}),
                )
                .map_err(|e| format!("no docs found (Context7: {c7}; web search: {e})"))?;
                Ok((
                    "web search".into(),
                    v["text"].as_str().unwrap_or("").to_string(),
                ))
            }
        }
    }
}

/// One step session's runner tools.
pub struct RunTools {
    db: Db,
    root: PathBuf,
    plan_id: i64,
    run_id: String,
    step_id: i64,
    session_id: String,
    /// The project's secrets, given to checks and never shown.
    pub vars: Vec<(String, String)>,
    docs: Box<dyn DocsSource>,
    /// Lanes plan step 11a: who does `screen_do` and `browser_do` jobs.
    screen: Box<dyn ScreenDoer>,
    /// Lanes plan step 5: the number of the step's piece this session does (None: the step's own session). A piece
    /// session has its own short list of tools (`PIECE_TOOLS`), with `piece_done` to end it.
    piece: Option<i64>,
}

/// The tools a piece's session has: what it needs to do its piece and report it, not the step's own (step_ready,
/// pieces_plan, handovers, blockers, the judge, the doctor), which stay with the step's session.
pub const PIECE_TOOLS: &[&str] = &[
    "index_get",
    "notes_get",
    "piece_done",
    "step_progress",
    "fact_add",
    "facts_search",
    "check_run",
    "grant_request",
    "docs_lookup",
    "screen_do",
    "browser_do",
];

fn s(args: &Value, k: &str) -> String {
    match &args[k] {
        Value::String(t) => t.trim().to_string(),
        Value::Array(a) => a
            .iter()
            .filter_map(|x| x.as_str())
            .collect::<Vec<_>>()
            .join("\n")
            .trim()
            .to_string(),
        _ => String::new(),
    }
}

fn err(e: rusqlite::Error) -> String {
    format!("the runner's database: {e}")
}

impl RunTools {
    pub fn new(db: Db, root: &Path, run_id: &str, step_id: i64, session_id: &str) -> Res<RunTools> {
        let step = db::step_get(&db, step_id)?;
        Ok(RunTools {
            db: db.clone(),
            root: root.to_path_buf(),
            plan_id: step.plan_id,
            run_id: run_id.to_string(),
            step_id,
            session_id: session_id.to_string(),
            vars: Vec::new(),
            docs: Box::new(Docs { master: None }),
            screen: Box::new(LoopDoer {
                db: db.clone(),
                master: None,
                plan_id: step.plan_id,
            }),
            piece: None,
        })
    }

    pub fn with_docs(mut self, docs: Box<dyn DocsSource>) -> RunTools {
        self.docs = docs;
        self
    }

    pub fn with_screen(mut self, screen: Box<dyn ScreenDoer>) -> RunTools {
        self.screen = screen;
        self
    }

    /// The tools of a piece's session (lanes plan step 5).
    pub fn for_piece(mut self, number: i64) -> RunTools {
        self.piece = Some(number);
        self
    }

    fn event(&self, actor: &str, event: &str, reason: &str, data: Value) -> Result<(), String> {
        db::timeline_add(
            &self.db,
            self.plan_id,
            Some(&self.run_id),
            Some(self.step_id),
            actor,
            event,
            reason,
            &data,
        )
        .map(|_| ())
        .map_err(err)
    }

    /// The short core (`handover::core`), or one part whole (`section`), or everything (`section = "all"`).
    fn step_get(&self, args: &Value) -> Result<String, String> {
        let key = s(args, "section");
        if key.is_empty() {
            return super::handover::core(&self.db, self.step_id).map_err(err);
        }
        super::handover::section_text(&self.db, self.step_id, &key)
            .map_err(err)?
            .ok_or_else(|| {
                format!(
                    "This step has no section \"{key}\" now; step_get() lists the ones it has, or ask for \"all\"."
                )
            })
    }

    /// The plan's notes folder (`notes.rs`): INDEX.md, a part, a step's index or one section of its details.
    fn notes_get(&self, args: &Value) -> Result<String, String> {
        let plan = db::plan_get(&self.db, self.plan_id).map_err(err)?;
        super::notes::read(&self.root, &plan.file, &s(args, "what"))
    }

    /// One section of the plan's index (`index.rs`), filtered by a step number or a piece of a path.
    fn index_get(&self, args: &Value) -> Result<String, String> {
        super::index::get(
            &self.db,
            self.plan_id,
            &s(args, "section"),
            &s(args, "filter"),
        )
    }

    /// The step's agent splits a big step into pieces (lanes plan step 4): checked, kept in `v2_pieces` (replacing the
    /// pieces nothing has started, and failed ones) and listed in the plan's index. The runner runs them when the
    /// turn ends (step 5).
    fn pieces_plan(&self, args: &Value) -> Result<String, String> {
        let new = super::pieces::from_args(args)?;
        let w = super::pieces::write(&self.db, self.plan_id, self.step_id, &new)?;
        let step = db::step_get(&self.db, self.step_id).map_err(err)?;
        let numbers: Vec<i64> = w.pieces.iter().map(|p| p.number).collect();
        self.event(
            "agent",
            super::pieces::PLANNED_EVENT,
            &format!("{} piece(s)", w.pieces.len()),
            json!({"pieces": numbers, "kept_started": w.kept_started}),
        )?;
        // The index file shows the pieces; a failure to write it does not undo them.
        let _ = super::index::rewrite(&self.db, self.plan_id);
        Ok(super::pieces::answer(&step, &w))
    }

    /// A piece's session ends its piece with its report (lanes plan step 5): kept with the piece and shown in the plan's
    /// index. The runner decides the piece's state when the session's turn ends.
    fn piece_done(&self, number: i64, args: &Value) -> Result<String, String> {
        let report = super::pieces::report_of(args)?;
        let p = super::pieces::of_step(&self.db, self.step_id)
            .map_err(err)?
            .into_iter()
            .find(|p| p.number == number)
            .ok_or(format!(
                "Piece {number} is not one of this step's pieces now."
            ))?;
        super::pieces::set_state(&self.db, self.step_id, number, &p.state, &report).map_err(err)?;
        self.event(
            "agent",
            super::pieces::REPORTED_EVENT,
            &format!("piece {number}: {}", report.lines().next().unwrap_or("")),
            json!({"piece": number, "session_id": self.session_id}),
        )?;
        let _ = super::index::rewrite(&self.db, self.plan_id);
        Ok("Report kept. End your turn now: the step's own session goes on with it.".into())
    }

    fn step_ready(&self, args: &Value) -> Result<String, String> {
        let summary = s(args, "summary");
        if summary.is_empty() {
            return Err("Say in a line what the step did (summary), with each claim and its proof (claims).".into());
        }
        if loopguard::naming_due(&self.db, &self.run_id, self.step_id).map_err(err)? {
            return Err("Name your approach first with approach_name: fresh eyes must take an approach that is not in \
                        the tried list, and the runner checks nothing until one is accepted."
                .into());
        }
        if doctor::diagnosis_due(&self.db, &self.run_id, self.step_id).map_err(err)? {
            return Err("Write your diagnosis first with diagnosis_write: the runner checks the evidence (the reproduce \
                        command fails, the hypothesis's test shows what you expected) and checks nothing until a \
                        diagnosis is taken."
                .into());
        }
        // A proof the runner could not read is sent back at once, so the agent puts it right in this turn.
        let problems = claims::problems(&args["claims"]);
        if !problems.is_empty() {
            return Err(format!(
                "Not taken: {}. A proof is \"check\" or \"check <id>\" (this step's checks), a command, a URL, or an \
                 object such as {{\"kind\": \"db\", \"db\": \"...\", \"query\": \"SELECT ...\"}}; call step_ready again.",
                problems.join("; ")
            ));
        }
        let given: Vec<Value> = args["claims"].as_array().cloned().unwrap_or_default();
        let unproved: Vec<String> = claims::given(&args["claims"])
            .into_iter()
            .filter(|g| matches!(claims::read_proof(&g.proof), Ok(claims::Proof::None)))
            .map(|g| g.claim)
            .collect();
        self.event(
            "agent",
            "step_ready",
            &summary,
            json!({"claims": given, "session_id": self.session_id}),
        )?;
        let mut answer = format!(
            "{READY_TAKEN} its checks, the red proof, static checks and the secret scan, the whole project's tests, \
             then each claim's proof (it runs them itself). Stop here; any failure comes back to this session with what \
             failed."
        );
        if !unproved.is_empty() {
            answer.push_str(&format!(
                " These claims have no proof: {}. A claim the runner can check is not done without one; a claim only a \
                 person can judge is reported as not verified.",
                unproved.join("; ")
            ));
        }
        Ok(answer)
    }

    /// Names the session's approach. The code compares it with the step's tried list and refuses one it already holds.
    fn approach_name(&self, args: &Value) -> Result<String, String> {
        let approach = s(args, "approach");
        if approach.is_empty() {
            return Err("Name the approach in a line (approach).".into());
        }
        let step = db::step_get(&self.db, self.step_id).map_err(err)?;
        if let Some((tried, why)) = loopguard::refusal(&self.db, &step, &approach).map_err(err)? {
            self.event(
                "runner",
                loopguard::REFUSED_EVENT,
                &format!("{approach}: already tried (\"{tried}\")"),
                loopguard::refused_data(&approach, &tried, &self.session_id),
            )?;
            let failed = if why.is_empty() {
                String::new()
            } else {
                format!(" It failed: {why}.")
            };
            return Err(format!(
                "Refused: this approach is already in the tried list as \"{tried}\".{failed} Name a different approach."
            ));
        }
        let why_new = s(args, "why_new");
        self.event(
            "agent",
            loopguard::NAMED_EVENT,
            &approach,
            json!({"approach": approach, "why_new": why_new, "session_id": self.session_id}),
        )?;
        Ok("Approach accepted and kept with your tries. Go ahead with it.".into())
    }

    /// The doctor's diagnosis. The runner checks it and its evidence itself (`doctor::examine`): rejected without.
    fn diagnosis_write(&self, args: &Value) -> Result<String, String> {
        if !doctor::in_stage(&self.db, &self.run_id, self.step_id).map_err(err)? {
            return Err("diagnosis_write is the doctor's tool; the runner has not called the doctor for this step.".into());
        }
        let step = db::step_get(&self.db, self.step_id).map_err(err)?;
        match doctor::examine(&self.db, &self.root, &self.vars, &step, args).map_err(err)? {
            Err(problems) => {
                let said = problems.join("; ");
                self.event(
                    "runner",
                    doctor::REJECTED_EVENT,
                    &said,
                    json!({"problems": problems, "session_id": self.session_id}),
                )?;
                Err(format!(
                    "Rejected: a diagnosis needs evidence the runner sees itself. {said}. Write it again with \
                     diagnosis_write."
                ))
            }
            Ok(mut d) => {
                d.session_id = self.session_id.clone();
                let data = serde_json::to_value(&d).unwrap_or(Value::Null);
                self.event(
                    "doctor",
                    doctor::DIAGNOSIS_EVENT,
                    &format!("{}; decided: {}", d.summary(), d.decided()),
                    data,
                )?;
                Ok(match d.decision.as_str() {
                    "approach" => "Diagnosis taken. Now fix the root cause with your approach, add a regression test that \
                                   fails without the fix, and call step_ready with each claim and its proof."
                        .to_string(),
                    _ => "Diagnosis taken. The runner acts on your decision when this turn ends; stop here.".to_string(),
                })
            }
        }
    }

    fn step_progress(&self, args: &Value) -> Result<String, String> {
        let line = s(args, "line");
        if line.is_empty() {
            return Err("Give a short line (line).".into());
        }
        self.event("agent", "progress", &line, json!({}))?;
        Ok("Noted.".into())
    }

    fn fact_add(&self, args: &Value) -> Result<String, String> {
        let kind = s(args, "kind");
        let kind = if kind.is_empty() {
            "finding".to_string()
        } else {
            kind
        };
        if !["finding", "decision", "promise"].contains(&kind.as_str()) {
            return Err("kind is finding, decision or promise.".into());
        }
        let text = s(args, "text");
        if text.is_empty() {
            return Err("Give the fact (text).".into());
        }
        let for_step = s(args, "for_step");
        if kind == "promise" && for_step.is_empty() {
            return Err("A promise names the step it is for (for_step).".into());
        }
        // A decision made for the owner keeps its reason: the report lists it, and the owner reads why.
        let why = s(args, "why");
        if kind == DECISION_KIND && why.is_empty() {
            return Err("A decision keeps its reason (why): what made you choose it.".into());
        }
        let text = if kind == DECISION_KIND {
            decision_text(&text, &why)
        } else {
            text
        };
        let f = db::fact_add(
            &self.db,
            self.plan_id,
            Some(self.step_id),
            &kind,
            &text,
            &for_step,
        )
        .map_err(err)?;
        let mut data = json!({"fact_id": f.id, "kind": kind});
        if kind == DECISION_KIND {
            data["why"] = json!(why);
            data["session_id"] = json!(self.session_id);
        }
        self.event("agent", "fact_added", &text, data)?;
        if kind == DECISION_KIND {
            return Ok(format!(
                "Decision {} kept; the run's report lists it for the owner. Go on.",
                f.id
            ));
        }
        Ok(format!("Fact {} kept.", f.id))
    }

    fn facts_search(&self, args: &Value) -> Result<String, String> {
        let query = s(args, "query");
        let found = if query.is_empty() {
            db::facts(&self.db, self.plan_id)
        } else {
            db::facts_search(&self.db, self.plan_id, &query)
        }
        .map_err(err)?;
        if found.is_empty() {
            return Ok("No facts match.".into());
        }
        Ok(found
            .iter()
            .map(|f| {
                let to = if f.for_step.is_empty() {
                    String::new()
                } else {
                    format!(" (for step {})", f.for_step)
                };
                format!("- {} {}{to}: {}", f.kind, f.id, f.text)
            })
            .collect::<Vec<_>>()
            .join("\n"))
    }

    /// The checks' environment as the runner gives it: the secrets, and on a copy-first run the addresses the runner
    /// moved to the copy's server (bank r71, F52: this session's own check runs still fetched the owner's server, so
    /// a check the runner would pass failed for the agent, which spent turns working round it).
    fn check_env<'e>(&self) -> Env<'e> {
        let mut env = Env::new(&self.root);
        env.vars = self.vars.clone();
        env.urls = db::timeline_of_run(&self.db, &self.run_id)
            .unwrap_or_default()
            .into_iter()
            .filter(|e| e.event == super::copysite::EVENT)
            .filter_map(|e| {
                let from = e.data["from"].as_str()?.to_string();
                let to = e.data["to"].as_str()?.to_string();
                Some((from, to))
            })
            .collect();
        env
    }

    fn check_run(&self, args: &Value) -> Result<String, String> {
        let checks = db::checks(&self.db, self.plan_id, Some(self.step_id)).map_err(err)?;
        let id = args["check_id"].as_i64();
        let Some(check) =
            checks
                .iter()
                .find(|c| Some(c.id) == id)
                .or(if id.is_none() && checks.len() == 1 {
                    checks.first()
                } else {
                    None
                })
        else {
            let ids: Vec<String> = checks
                .iter()
                .map(|c| format!("{} ({})", c.id, check_words(c)))
                .collect();
            return Err(format!(
                "Name one of this step's checks (check_id): {}",
                ids.join(", ")
            ));
        };
        let mut env = self.check_env();
        let o = checks::run_check(&self.db, check, Some(&self.run_id), &mut env).map_err(err)?;
        let verdict = match o.ok {
            Some(true) => "passed",
            Some(false) => "failed",
            None => "not a pass or fail",
        };
        Ok(format!("Check {} {verdict}.\n{}", check.id, o.output))
    }

    /// The owner's remembered no that covers a grant blocker's detail, in words (`grants::denied_why`).
    fn denied(&self, detail: &Value) -> Res<Option<String>> {
        let (Some(kind), Some(action)) = (
            Kind::parse(detail["target_kind"].as_str().unwrap_or("")),
            Action::parse(detail["action"].as_str().unwrap_or("")),
        ) else {
            return Ok(None);
        };
        let mut gate = Gate::new(&self.root, &self.root);
        gate.denied = db::denials_for(&self.db, self.plan_id, Some(self.step_id))?;
        let op = Op {
            kind,
            target: detail["target"].as_str().unwrap_or("").to_string(),
            action,
            host: detail["host"]
                .as_str()
                .filter(|h| !h.is_empty())
                .map(String::from),
        };
        Ok(gate.denial_for(&op).map(super::grants::denied_why))
    }

    fn grant_request(&self, args: &Value) -> Result<String, String> {
        let kind = Kind::parse(&s(args, "kind")).ok_or(
            "kind is one of path, host, url, service, database, repo, container, process, package, program.",
        )?;
        let action = Action::parse(&s(args, "action")).ok_or(
            "action is one of read, run, write, restart, stop, deploy, delete, rewrite, send.",
        )?;
        let target = s(args, "target");
        if target.is_empty() {
            return Err("Name the target (target).".into());
        }
        let why = s(args, "why");
        if why.is_empty() {
            return Err("Say why the step needs it (why).".into());
        }
        let host = Some(s(args, "host")).filter(|h| !h.is_empty());
        let plan = db::plan_get(&self.db, self.plan_id).map_err(err)?;
        let mut gate = Gate::for_step(
            &self.db,
            self.plan_id,
            Some(self.step_id),
            &self.root,
            &self.root.join(&plan.file),
        )
        .map_err(err)?;
        let op = Op {
            kind,
            target: target.clone(),
            action,
            host,
        };
        let words = op.to_string();
        // A part the parser cannot read is answered as the command is: open only with a grant for its words.
        let decided =
            if kind == Kind::Program && action == Action::Run && commands::is_unknown_part(&target)
            {
                gate.unknown_part(&target, op.host.clone())
            } else {
                gate.ops(std::slice::from_ref(&op), &words)
            };
        match decided {
            Decision::Allow(w) => {
                self.event(
                    "runner",
                    "grant_answered",
                    &format!("{words}: already allowed ({w})"),
                    json!({}),
                )?;
                Ok(format!("Already allowed ({w}). Go ahead."))
            }
            Decision::Never(w) => {
                self.event(
                    "runner",
                    "grant_refused",
                    &format!("{words}: {w}"),
                    json!({}),
                )?;
                if w.starts_with("decision ") {
                    // The owner's remembered no: answered from it, never asked again.
                    return Err(format!("The owner said no: {w}."));
                }
                Err(format!(
                    "Never during a run: {w}. Find another way within the grants."
                ))
            }
            Decision::Wait(w) => Err(w),
            Decision::Need(n) => {
                let need = n.words();
                // Answered in the start form (the owner said no): answered from it, never asked again.
                let asked = json!({"target_kind": n.kind, "target": n.target, "action": n.action, "host": n.host.clone().unwrap_or_default()});
                if let Some(w) = startform::answered_before(
                    &self.db,
                    self.plan_id,
                    Some(self.step_id),
                    Some(&self.run_id),
                    &self.root,
                    "grant",
                    &asked,
                )
                .map_err(err)?
                {
                    return Err(w);
                }
                let open = db::blockers_open(&self.db, self.plan_id).map_err(err)?;
                if let Some(b) = open.iter().find(|b| b.kind == "grant" && b.need == need) {
                    return Ok(format!(
                        "Already asked (blocker {}). Go on with other work that does not need it.",
                        b.id
                    ));
                }
                let detail = json!({"target_kind": n.kind, "target": n.target, "action": n.action, "host": n.host.clone().unwrap_or_default()});
                // Step 49b: a part the gate cannot read, run on this machine, is the plan's judge's question first;
                // what it cannot settle reaches the owner. A grant that names another machine, sending, money or
                // accounts is never the judge's: it goes on to the owner below.
                if n.kind == "program"
                    && n.action == "run"
                    && n.host.is_none()
                    && commands::is_unknown_part(&target)
                {
                    self.event(
                        "agent",
                        JUDGE_ASKED_EVENT,
                        &format!("{GRANT_PROGRAM}: {need}"),
                        json!({"kind": GRANT_PROGRAM, "question": need, "checked": why, "options": [],
                               "detail": detail, "doctor": false, "session_id": self.session_id}),
                    )?;
                    return Ok(JUDGE_WAIT.into());
                }
                let step = db::step_get(&self.db, self.step_id).map_err(err)?;
                let raise = blockers::Raise {
                    kind: "grant".into(),
                    need: need.clone(),
                    tried: why.clone(),
                    detail,
                    by: "agent".into(),
                };
                let b =
                    blockers::raise(&self.db, &step, Some(&self.run_id), &raise).map_err(err)?;
                self.event(
                    "agent",
                    "grant_requested",
                    &format!("{need}: {why}"),
                    json!({"blocker_id": b.id}),
                )?;
                Ok(format!(
                    "Asked once in the owner's Inbox (blocker {}); the run goes on. Go on with work that does not \
                     need it; when nothing else is left, write the handover and end your turn.",
                    b.id
                ))
            }
        }
    }

    fn step_blocked(&self, args: &Value) -> Result<String, String> {
        let kind = s(args, "kind");
        if !BLOCKER_KINDS.contains(&kind.as_str()) {
            return Err(format!("kind is one of: {}.", BLOCKER_KINDS.join(", ")));
        }
        let need = s(args, "need");
        if need.is_empty() {
            return Err("Say exactly what is needed (need).".into());
        }
        // Step 49: a decision or a stuck step is never sent straight to the owner: it goes to the plan's judge, which
        // answers in this session or (from the doctor, or when it truly cannot decide) brings it to the owner. The
        // owner's own kinds (a secret, money, a grant, what only the owner's hands or knowledge give, a design change)
        // go on to the owner below.
        if !blockers::OWNER_KINDS.contains(&kind.as_str()) {
            let doctor = doctor::in_stage(&self.db, &self.run_id, self.step_id).map_err(err)?;
            self.event(
                "agent",
                JUDGE_ASKED_EVENT,
                &format!("{kind}: {need}"),
                json!({"kind": kind, "question": need, "checked": s(args, "tried"),
                       "options": if args["options"].is_array() { args["options"].clone() } else { args["answers"].clone() },
                       "detail": blocker_detail(&kind, args), "doctor": doctor, "session_id": self.session_id}),
            )?;
            return Ok(JUDGE_WAIT.into());
        }
        let tried = s(args, "tried");
        if tried.is_empty() && kind != "secret" && kind != "money" {
            let sent_back = db::timeline_of_run(&self.db, &self.run_id)
                .map_err(err)?
                .iter()
                .any(|e| e.event == "blocker_sent_back" && e.step_id == Some(self.step_id));
            if !sent_back {
                self.event(
                    "runner",
                    "blocker_sent_back",
                    &format!("{kind}: {need} (no tries named)"),
                    json!({}),
                )?;
                return Err("Look it up first. Before a blocker: (1) look in the project's files, the plan's facts \
                            (facts_search) and its memory; (2) use what is granted: saved sign-ins, the test login, \
                            the scratch database; (3) find another way within the grants: a local test instead of \
                            the live site, a fake clock instead of waiting; (4) ask for a grant with grant_request. \
                            Then call step_blocked again and name what you tried (tried)."
                    .into());
            }
        }
        let mut detail = blocker_detail(&kind, args);
        if let Some(p) = blockers::problems(&kind, &detail) {
            return Err(p);
        }
        // A grant to stop a process by its number is asked as what the process is (program and port), as the gate
        // words it: the number is gone or reused by the time the owner answers, and a process that exited needs nothing.
        if kind == "grant"
            && text_of(&detail, "target_kind") == "process"
            && text_of(&detail, "action") == "stop"
            && text_of(&detail, "host").is_empty()
            && text_of(&detail, "target").trim().parse::<u32>().is_ok()
        {
            let plan = db::plan_get(&self.db, self.plan_id).map_err(err)?;
            let mut gate = Gate::for_step(
                &self.db,
                self.plan_id,
                Some(self.step_id),
                &self.root,
                &self.root.join(&plan.file),
            )
            .map_err(err)?;
            let op = Op {
                kind: Kind::Process,
                target: text_of(&detail, "target"),
                action: Action::Stop,
                host: None,
            };
            match gate.ops(std::slice::from_ref(&op), &op.to_string()) {
                Decision::Allow(w) => {
                    self.event(
                        "runner",
                        "grant_answered",
                        &format!("{op}: already allowed ({w})"),
                        json!({}),
                    )?;
                    return Ok(format!("Already allowed ({w}). Go ahead."));
                }
                Decision::Need(n) => detail["target"] = json!(n.target),
                _ => {}
            }
        }
        // A check that cannot run as written, with a runnable replacement that passes: swapped here, never asked.
        if kind == "design_change"
            && let Some(done) = self.swap_unrunnable_check(&need, &detail)?
        {
            return Ok(done);
        }
        // A grant said no to, or a secret given or skipped, in the start form is answered from it: never asked again.
        if let Some(w) = startform::answered_before(
            &self.db,
            self.plan_id,
            Some(self.step_id),
            Some(&self.run_id),
            &self.root,
            &kind,
            &detail,
        )
        .map_err(err)?
        {
            return Err(w);
        }
        // A grant the owner said no to and asked not to be asked again: answered from that, never raised.
        if kind == "grant"
            && let Some(w) = self.denied(&detail).map_err(err)?
        {
            self.event("runner", "grant_refused", &w, json!({}))?;
            return Err(format!("The owner said no: {w}."));
        }
        // A question for the owner, once he has said or settled anything in this plan, goes to the plan's judge first:
        // what he already answered (in the start form's chat, the run chat or an earlier Inbox answer) is answered
        // from the record and never asked again (Mac 2026-12-10, "Invoice totals": the currency sign he gave in the
        // start form's chat was asked for again in the Inbox).
        if kind == "owner_action"
            && !blockers::owner_record(&self.db, self.plan_id)
                .map_err(err)?
                .is_empty()
        {
            self.event(
                "agent",
                JUDGE_ASKED_EVENT,
                &format!("{kind}: {need}"),
                json!({"kind": blockers::ON_RECORD, "blocked_kind": kind, "question": need, "checked": tried,
                       "detail": detail, "doctor": false, "session_id": self.session_id}),
            )?;
            return Ok(JUDGE_WAIT.into());
        }
        let step = db::step_get(&self.db, self.step_id).map_err(err)?;
        let raise = blockers::Raise {
            kind: kind.clone(),
            need: need.clone(),
            tried: tried.clone(),
            detail,
            by: "agent".into(),
        };
        // Blocked again on the same question (a new run, other words): the open blocker is updated, never a second.
        let open = blockers::open_copy(&self.db, &step, &raise).map_err(err)?;
        let again = open.is_some();
        let b = match open {
            Some(old) => blockers::renew(&self.db, old.id, Some(&self.run_id), &raise),
            None => blockers::raise(&self.db, &step, Some(&self.run_id), &raise),
        }
        .map_err(err)?;
        self.event(
            "agent",
            "step_blocked",
            &format!("{kind}: {need}"),
            json!({"blocker_id": b.id, "tried": tried, "again": again}),
        )?;
        let asked = if again {
            "was asked before and is updated with your need"
        } else {
            "is with the owner"
        };
        Ok(format!(
            "Blocker {} {asked}; this step is set aside and the run goes on with other steps. If work is in \
             progress, write the handover (handover_write) now, then end your turn.",
            b.id
        ))
    }

    /// A step's check that cannot run as written (its words are prose, not a program) and a replacement the step's
    /// agent offers (a command or tests check): the runner runs the replacement itself, under the step's grants, and
    /// when it passes the check is swapped and the timeline says so; the step goes on and the owner is not asked
    /// (bank b8 on 0.1.92, step 7). None when it does not apply or the replacement does not pass: the question goes
    /// to the owner as before. A check that is a real program is never swapped this way.
    fn swap_unrunnable_check(&self, need: &str, detail: &Value) -> Result<Option<String>, String> {
        let step = db::step_get(&self.db, self.step_id).map_err(err)?;
        let all = db::checks(&self.db, self.plan_id, Some(self.step_id)).map_err(err)?;
        let replaces = s(detail, "replaces");
        let old = match blockers::replaced_check(&self.db, &step, &replaces).map_err(err)? {
            Some(c) => c,
            None => {
                // No replaced line given: "Check 36 ..." in the need names the check by its number.
                let n = need.to_lowercase().split("check ").nth(1).and_then(|r| {
                    r.chars()
                        .take_while(char::is_ascii_digit)
                        .collect::<String>()
                        .parse::<i64>()
                        .ok()
                });
                match n.and_then(|n| all.iter().find(|c| c.id == n)) {
                    Some(c) => c.clone(),
                    None => return Ok(None),
                }
            }
        };
        let old_words = check_words(&old);
        if old.kind != "words" && super::import::check_from_words(&old_words).0 != "words" {
            return Ok(None);
        }
        let (kind, spec) =
            super::import::check_from_words(blockers::check_line(&s(detail, "proposal")));
        if kind != "command" && kind != "tests" {
            return Ok(None);
        }
        let command = spec["command"].as_str().unwrap_or_default().to_string();
        let plan = db::plan_get(&self.db, self.plan_id).map_err(err)?;
        let mut gate = Gate::for_step(
            &self.db,
            self.plan_id,
            Some(self.step_id),
            &self.root,
            &self.root.join(&plan.file),
        )
        .map_err(err)?;
        if !matches!(gate.command(&command, None), Decision::Allow(_)) {
            return Ok(None);
        }
        let mut env = self.check_env();
        if checks::run_spec(&kind, &spec, &mut env).ok != Some(true) {
            return Ok(None);
        }
        // The same check runs the command from now on: its place in the step stays, and so do the plan's words.
        let mut spec = spec;
        spec["text"] = json!(old_words);
        db::check_set(&self.db, old.id, &kind, &spec).map_err(err)?;
        let new = &old;
        self.event(
            "runner",
            "check_replaced",
            &format!(
                "step {}: check {} could not run as written (\"{old_words}\"); replaced by the {kind} check `{command}`, which the runner ran and passed",
                step.number, old.id
            ),
            json!({"old_check_id": old.id, "old_text": old_words, "new_check_id": new.id, "command": command, "kind": kind}),
        )?;
        Ok(Some(format!(
            "Check {} could not run as written and is replaced by `{command}`, which the runner ran and which passed. No \
             question goes to the owner; go on with the step.",
            old.id
        )))
    }

    /// A question for the plan's judge (step 49): kept for the runner, which asks the judge when the turn ends.
    fn ask_judge(&self, args: &Value) -> Result<String, String> {
        let question = s(args, "question");
        if question.is_empty() {
            return Err("Say the question (question).".into());
        }
        self.event(
            "agent",
            JUDGE_ASKED_EVENT,
            &question,
            json!({"kind": "question", "question": question, "checked": s(args, "checked"),
                   "options": args["options"].clone(), "doctor": false, "session_id": self.session_id}),
        )?;
        Ok(JUDGE_WAIT.into())
    }

    fn handover_write(&self, args: &Value) -> Result<String, String> {
        let missing: Vec<&str> = ["goal_check", "next_action"]
            .into_iter()
            .filter(|k| s(args, k).is_empty())
            .map(|k| {
                HANDOVER_PARTS
                    .iter()
                    .find(|(p, _)| *p == k)
                    .map(|(_, l)| *l)
                    .unwrap_or(k)
            })
            .collect();
        if !missing.is_empty() {
            return Err(format!("A handover needs: {}.", missing.join(" and ")));
        }
        let mut body = serde_json::Map::new();
        for (k, _) in HANDOVER_PARTS {
            body.insert((*k).to_string(), json!(s(args, k)));
        }
        let id = db::handover_add(
            &self.db,
            self.step_id,
            &self.session_id,
            &Value::Object(body),
        )
        .map_err(err)?;
        self.event(
            "agent",
            "handover_written",
            &s(args, "next_action"),
            json!({"handover_id": id}),
        )?;
        Ok("Handover kept. The next session starts from it.".into())
    }

    /// `screen_do` / `browser_do` (lanes plan step 11a): a small model does the job; the agent gets text.
    fn screen_do(&self, browser: bool, args: &Value) -> Result<String, String> {
        let job = s(args, "job");
        if job.is_empty() {
            return Err("Say what to do (job), in plain words.".into());
        }
        let text = self.screen.run(browser, &job)?;
        let name = if browser { "browser_do" } else { "screen_do" };
        self.event("agent", name, &checks::tail(&job, 200), json!({}))?;
        Ok(text)
    }

    fn docs_lookup(&self, args: &Value) -> Result<String, String> {
        let library = s(args, "library");
        if library.is_empty() {
            return Err("Name the library or API (library).".into());
        }
        let topic = s(args, "topic");
        let (source, text) = self.docs.lookup(&library, &topic)?;
        let text = checks::tail(&text, 12_000);
        let first: String = text
            .lines()
            .filter(|l| !l.trim().is_empty())
            .take(3)
            .collect::<Vec<_>>()
            .join(" ");
        let note = format!(
            "docs for {library}{}: looked up ({source}): {}",
            if topic.is_empty() {
                String::new()
            } else {
                format!(" ({topic})")
            },
            checks::tail(&first, 300)
        );
        db::fact_add(
            &self.db,
            self.plan_id,
            Some(self.step_id),
            "finding",
            &note,
            "",
        )
        .map_err(err)?;
        Ok(format!("From {source}:\n{text}"))
    }

    pub fn run_tool(&self, name: &str, args: &Value) -> Result<String, String> {
        if let Some(n) = self.piece {
            if name == "piece_done" {
                return self.piece_done(n, args);
            }
            if !PIECE_TOOLS.contains(&name) {
                return Err(format!(
                    "{name} is not for a piece's session: do your piece and end it with piece_done; the step's own \
                     session does the rest."
                ));
            }
        }
        match name {
            "step_get" => self.step_get(args),
            "notes_get" => self.notes_get(args),
            "index_get" => self.index_get(args),
            "pieces_plan" => self.pieces_plan(args),
            "step_ready" => self.step_ready(args),
            "step_progress" => self.step_progress(args),
            "approach_name" => self.approach_name(args),
            "diagnosis_write" => self.diagnosis_write(args),
            "fact_add" => self.fact_add(args),
            "facts_search" => self.facts_search(args),
            "check_run" => self.check_run(args),
            "grant_request" => self.grant_request(args),
            "step_blocked" => self.step_blocked(args),
            "ask_judge" => self.ask_judge(args),
            "handover_write" => self.handover_write(args),
            "docs_lookup" => self.docs_lookup(args),
            "screen_do" => self.screen_do(false, args),
            "browser_do" => self.screen_do(true, args),
            "piece_done" => Err("piece_done is only for a piece's session.".into()),
            other => Err(format!("No tool {other}.")),
        }
    }
}

fn tool(name: &str, description: &str, props: Value, required: &[&str]) -> Value {
    json!({
        "name": name,
        "description": description,
        "inputSchema": {"type": "object", "properties": props, "required": required},
    })
}

fn str_prop(d: &str) -> Value {
    json!({"type": "string", "description": d})
}

pub fn definitions() -> Value {
    let mut handover = serde_json::Map::new();
    for (k, label) in HANDOVER_PARTS {
        handover.insert(
            (*k).to_string(),
            str_prop(&format!("{label}: {}", super::handover::hint(k))),
        );
    }
    json!([
        tool(
            "step_get",
            "Call it first. With no section: the brief, this step's contract, its checks and grants, the settled facts, the last handover's next action, and a list of the other sections with their sizes. With a section (handover, facts, index, or any listed): that section whole; \"all\": everything.",
            json!({"section": str_prop("Optional: a section named in the list step_get() gives, or \"all\"")}),
            &[]
        ),
        tool(
            "notes_get",
            "The plan's notes, written by the runner: with no argument INDEX.md (one line per plan section); \"part <k>\" (one line per step); \"step <n>\" (that step's index); \"step <n> <section>\" (one section of its details: outcome, files, tries, decisions, owner, handover, timeline); \"step <n> all\"; \"changelog\" or \"changelog <k>\".",
            json!({"what": str_prop("Empty, \"part 2\", \"step 12\", \"step 12 handover\", \"changelog\"")}),
            &[]
        ),
        tool(
            "index_get",
            "One section of the plan's index: code_map (files of the folders the plan touches, with their symbols and lines), steps (state and files), decisions, interfaces (what finished steps added, path:line), step_pieces (the size rule and the pieces big steps were split into) or pieces (piece reports).",
            json!({
                "section": {"type": "string", "enum": ["code_map", "steps", "decisions", "interfaces", "step_pieces", "pieces"]},
                "filter": str_prop("A step number, or a piece of a path"),
            }),
            &["section"],
        ),
        tool(
            "pieces_plan",
            &format!(
                "Split a big step into pieces, each to be done by a fresh session the runner starts when your turn ends; your session then goes on with their reports. {} Writing again replaces the pieces nothing has started and the failed ones; an empty list keeps the step whole.",
                super::pieces::size_rule()
            ),
            json!({
                "pieces": {"type": "array", "items": {"type": "object", "properties": {
                    "number": {"type": "integer", "description": "1, 2, 3 ... unique in the step"},
                    "title": str_prop("What the piece does, in a line"),
                    "files": {"type": "array", "items": {"type": "string"}, "description": "The files it works on (at least one)"},
                    "needs": {"type": "array", "items": {"type": "integer"}, "description": "The numbers of the pieces it waits for (no loops)"},
                    "mode": {"type": "string", "enum": super::pieces::MODES, "description": "together: beside the other ready pieces; in_order: after the pieces numbered before it; alone: with nothing else running"},
                    "model": str_prop(super::pieces::MODEL_RULE),
                }, "required": ["number", "title", "files"]}},
            }),
            &["pieces"],
        ),
        tool(
            "step_ready",
            "You think the step is done. Give a summary and every concrete claim with its proof. The runner runs each proof itself: a checkable claim with no proof, or a failing proof, means the step is not done; a claim only a person can judge is reported as not verified. You cannot mark the step done.",
            json!({
                "summary": str_prop("What the step did, in a line"),
                "claims": {"type": "array", "items": {"type": "object", "properties": {
                    "claim": str_prop("One concrete claim (\"settings are saved\")"),
                    "proof": {
                        "type": ["string", "object"],
                        "description": "What proves it, run by the runner: \"check\" (this step's checks) or \"check <id>\"; a command (exit 0 passes); a URL (GET, status 200); or an object {\"kind\": \"command\", \"command\", \"contains\"} | {\"kind\": \"url\", \"url\", \"contains\"} | {\"kind\": \"db\", \"db\", \"query\", \"contains\"} (read-only) | {\"kind\": \"file\", \"path\", \"contains\"} | {\"kind\": \"page\", \"url\", \"contains\"}",
                    },
                }, "required": ["claim"]}},
            }),
            &["summary"],
        ),
        tool(
            "step_progress",
            "A short line for the run's timeline. Not required.",
            json!({"line": str_prop("What is done now, what is next")}),
            &["line"]
        ),
        tool(
            "approach_name",
            "Name the approach you take in a line. Fresh eyes must do this before anything else; the runner compares it with the step's tried list by code and refuses an approach already tried.",
            json!({"approach": str_prop("The approach, in a line"), "why_new": str_prop("How it differs from what was tried")}),
            &["approach"],
        ),
        tool(
            "fact_add",
            "Keep a finding, a decision, or a promise to a later step, so later sessions and steps know it. A choice the brief does not settle and that can be undone is yours: decide it and keep it as a decision with its reason (why); the run's report lists it for the owner, who can change it with a word in the chat.",
            json!({
                "kind": {"type": "string", "enum": ["finding", "decision", "promise"]},
                "text": str_prop("The fact; for a decision, what you chose"),
                "why": str_prop("For a decision (required): why you chose it"),
                "for_step": str_prop("For a promise: the step number it is for"),
            }),
            &["text"],
        ),
        tool(
            "facts_search",
            "Look through the plan's facts.",
            json!({"query": str_prop("Words to find; empty lists all")}),
            &[]
        ),
        tool(
            "check_run",
            "Run one of this step's checks now and see its result.",
            json!({"check_id": {"type": "integer"}}),
            &[]
        ),
        tool(
            "grant_request",
            "Ask for something outside the grants. Answered at once when a grant or rule covers it; otherwise asked once in the owner's Inbox while the run goes on.",
            json!({
                "kind": {"type": "string", "enum": ["path", "host", "url", "service", "database", "repo", "container", "process", "package", "program"]},
                "target": str_prop("The folder, host, service, database…"),
                "action": {"type": "string", "enum": ["read", "run", "write", "restart", "stop", "deploy", "delete", "rewrite", "send"]},
                "host": str_prop("The machine it is on, when not this one"),
                "why": str_prop("Why the step needs it"),
            }),
            &["kind", "target", "action", "why"],
        ),
        tool(
            "step_blocked",
            "A typed blocker, only for what the owner alone can settle: a secret, money, an action outside the plan's world that cannot be undone (a grant, or an owner_action for what only the owner's hands can do or a fact only the owner knows) or a change to the agreed design. A choice that can be undone is yours: decide it and record it with fact_add (kind decision); a decision or stuck blocker goes to the plan's judge (as ask_judge), never straight to the owner. Only after looking it up, using what is granted, trying another way within the grants and grant_request. Name what you tried. Each kind brings what it needs: grant: target_kind, target, action (host); secret: name (the variable it is kept as); decision: options; design_change: proposal (the brief line), replaces, why; owner_action: steps (exact guided steps) for what the owner does by hand, and screen true when the chat's screen hands could do them while the owner is there; or asks (the question) for a value only the owner knows (a name, a word, his choice): never steps like \"reply with it\", and the owner's answer in words goes to the step at once. Asking again for the same step updates its open blocker. The owner's answer comes back as a grant, a brief line or a note, and the step runs again.",
            json!({
                "kind": {"type": "string", "enum": BLOCKER_KINDS},
                "need": str_prop("Exactly what is needed"),
                "tried": str_prop("What you tried first"),
                "target_kind": {"type": "string", "enum": ["path", "host", "url", "service", "database", "repo", "container", "process", "package", "program"], "description": "grant: what kind of target"},
                "target": str_prop("grant: the folder, host, service, database…"),
                "action": {"type": "string", "enum": ["read", "run", "write", "restart", "stop", "deploy", "delete", "rewrite", "send"], "description": "grant: the action"},
                "host": str_prop("grant: the machine it is on, when not this one"),
                "name": str_prop("secret: the environment variable it is kept as (DB_PASSWORD)"),
                "options": {"type": "array", "items": {"type": "string"}, "description": "decision: the choices"},
                "proposal": str_prop("design_change: the brief line it would become"),
                "replaces": str_prop("design_change: the brief line it replaces"),
                "why": str_prop("design_change: why the brief cannot work as it is"),
                "steps": {"type": "array", "items": {"type": "string"}, "description": "owner_action: exact guided steps (open X, click Y, paste into Z)"},
                "asks": str_prop("owner_action: the question, when the step needs a value only the owner knows (\"Which fruit is your favourite? One word.\"); his answer in words goes to the step"),
                "screen": {"type": "boolean", "description": "owner_action: the chat's screen hands could do these steps while the owner is there (the owner is offered \"I can do it on your screen now\")"},
                "answers": {"type": "array", "items": {"type": "string"}, "description": "Suggested answers (a decision's options)"},
            }),
            &["kind", "need"],
        ),
        tool(
            "ask_judge",
            "Ask the plan's judge when you are unsure and the brief, the facts and the project do not settle it: which way to take, whether something is in the step's scope, how to read a requirement. Say what you already checked. End your turn after asking: the judge's answer with its reasons comes as your next message. Not for a secret, money, a grant or what only the owner knows (step_blocked).",
            json!({
                "question": str_prop("The question, in full"),
                "checked": str_prop("What you already looked up or tried"),
                "options": {"type": "array", "items": {"type": "string"}, "description": "The ways you see, when it is a choice"},
            }),
            &["question"],
        ),
        tool(
            "diagnosis_write",
            "The doctor's diagnosis with its evidence: the runner runs the reproduce command (it must fail) and the hypothesis's test (its output must show expect) itself, and rejects a diagnosis without that evidence. Then the decision: approach, split, check_wrong, owner or cannot.",
            json!({
                "reproduce": str_prop("The command that shows the failure (run by the runner; it must fail)"),
                "shows": str_prop("Text the failing output shows (optional)"),
                "narrowed": str_prop("Where the cause is: file, function, the smallest failing case"),
                "hypothesis": str_prop("The root cause, in a line"),
                "test": str_prop("The probe that tests the hypothesis (added logging, a small script)"),
                "expect": str_prop("The text the probe's output shows when the hypothesis holds"),
                "decision": {"type": "string", "enum": doctor::DECISIONS},
                "approach": str_prop("approach: the specific new approach, in a line"),
                "sub_steps": {"type": "array", "description": "split: the sub-steps, each with its own checks", "items": {"type": "object", "properties": {
                    "title": str_prop("The sub-step's title"),
                    "goal": str_prop("Its goal"),
                    "requirements": {"type": "array", "items": {"type": "string"}},
                    "needs": {"type": "array", "items": {"type": "string"}},
                    "checks": {"type": "array", "items": {"type": "object", "properties": {
                        "kind": {"type": "string", "enum": super::change::CHECK_KINDS},
                        "spec": {"type": "object", "description": "command: {command}; file: {path, contains}; url/page: {url, contains}"},
                    }, "required": ["kind", "spec"]}},
                }, "required": ["title", "checks"]}},
                "check_id": {"type": "integer", "description": "check_wrong: the step's check that is wrong"},
                "check_why": str_prop("check_wrong: why the check itself is wrong"),
                "check_fault": str_prop("check_wrong: the fault in a few words, general enough to name the same fault on another check (\"check runs on the live database\")"),
                "replace": {"type": "object", "description": "check_wrong: the right check ({kind, spec}); leave out to remove it"},
                "question": str_prop("owner: the typed question for the owner"),
                "answers": {"type": "array", "items": {"type": "string"}, "description": "owner: the answers offered"},
                "reasons": str_prop("owner / cannot: why"),
            }),
            &[
                "reproduce",
                "narrowed",
                "hypothesis",
                "test",
                "expect",
                "decision"
            ],
        ),
        tool(
            "handover_write",
            "The structured handover for the next session. Goal check and Next action are required.",
            Value::Object(handover),
            &["goal_check", "next_action"]
        ),
        tool(
            "screen_do",
            "Have a small model do a job on the owner's screen (windows, apps, anything outside the browser) with the mouse and keyboard, and tell you in text what it did and saw. Say the job in plain words, with what you want to know. You get no picture. If the job needs the owner's yes, it stops and the answer holds the question.",
            json!({"job": str_prop("What to do and what to report back, in plain words")}),
            &["job"],
        ),
        tool(
            "browser_do",
            "Have a small model do a job in Jagnar's own browser (open a page, click, fill a form, read what is there) and tell you in text what it did and saw. Say the job in plain words, with what you want to know. You get no picture. If the job needs the owner's yes, it stops and the answer holds the question.",
            json!({"job": str_prop("What to do and what to report back, in plain words")}),
            &["job"],
        ),
        tool(
            "docs_lookup",
            "Current documentation for a library or API. Check a library's current API before using it.",
            json!({"library": str_prop("The library or API"), "topic": str_prop("The part of it")}),
            &["library"],
        ),
    ])
}

/// The tools of a piece's session (lanes plan step 5): `PIECE_TOOLS`, with `piece_done`.
pub fn piece_definitions() -> Value {
    let mut out: Vec<Value> = definitions()
        .as_array()
        .cloned()
        .unwrap_or_default()
        .into_iter()
        .filter(|t| t["name"].as_str().is_some_and(|n| PIECE_TOOLS.contains(&n)))
        .collect();
    out.insert(
        1,
        tool(
            "piece_done",
            "Your piece is done (or as far as it goes): give what changed, the interfaces you added and anything left. \
             Then end your turn; the step's own session goes on with your report. A piece session that ends without \
             it counts as failed.",
            json!({
                "changed": str_prop("What the piece changed: files and what in them"),
                "interfaces": str_prop("Functions, types or commands you added, with path:line"),
                "left": str_prop("Anything left undone or for the step's session to settle"),
            }),
            &["changed"],
        ),
    );
    Value::Array(out)
}

impl Tools for RunTools {
    fn name(&self) -> &'static str {
        SERVER_NAME
    }
    fn instructions(&self) -> &'static str {
        INSTRUCTIONS
    }
    fn list(&self) -> Value {
        if self.piece.is_some() {
            piece_definitions()
        } else {
            definitions()
        }
    }
    fn call(&mut self, name: &str, args: &Value) -> Value {
        text_result(self.run_tool(name, args))
    }
}

/// The MCP server entry for a step session's config (`mcpServers`).
pub fn server_entry(
    exe: &Path,
    root: &Path,
    db_file: &Path,
    run_id: &str,
    step_id: i64,
    session_id: &str,
) -> Value {
    json!({
        "type": "stdio",
        "command": exe,
        "args": [
            "--mcp-run", root, "--db", db_file, "--run", run_id, "--step", step_id.to_string(), "--session", session_id,
        ],
    })
}

/// A piece session's entry (lanes plan step 5): the step's, with the piece's number.
pub fn piece_entry(
    exe: &Path,
    root: &Path,
    db_file: &Path,
    run_id: &str,
    step_id: i64,
    piece: i64,
) -> Value {
    let mut e = server_entry(
        exe,
        root,
        db_file,
        run_id,
        step_id,
        crate::agent::SESSION_ARG,
    );
    if let Some(a) = e["args"].as_array_mut() {
        a.push(json!("--piece"));
        a.push(json!(piece.to_string()));
    }
    e
}

/// `jagnar --mcp-run <project folder> --db <database> --run <run id> --step <step id> [--session <id>] [--piece <n>]`.
pub fn serve_from_args(args: &[String]) -> Result<(), String> {
    let at = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .cloned()
    };
    let root = args
        .get(2)
        .filter(|a| !a.starts_with("--"))
        .cloned()
        .ok_or("--mcp-run needs the project folder")?;
    let db_file = at("--db").ok_or("--mcp-run needs --db")?;
    let run = at("--run").ok_or("--mcp-run needs --run")?;
    let step: i64 = at("--step")
        .and_then(|s| s.parse().ok())
        .ok_or("--mcp-run needs --step")?;
    let session = at("--session").unwrap_or_default();
    let db = Db::open(Path::new(&db_file)).map_err(|e| e.to_string())?;
    let root = Path::new(&root)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(&root));
    let master = Path::new(&db_file).parent().map(Path::to_path_buf);
    let mut tools = RunTools::new(db, &root, &run, step, &session)
        .map_err(|e| format!("step {step} is not in the database {db_file}: {e}"))?
        .with_docs(Box::new(Docs {
            master: master.clone(),
        }));
    tools.screen = Box::new(LoopDoer {
        db: tools.db.clone(),
        master,
        plan_id: tools.plan_id,
    });
    if let Some(n) = at("--piece").and_then(|s| s.parse().ok()) {
        tools = tools.for_piece(n);
    }
    crate::mcp::serve(&mut tools);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mcp::answer;
    use crate::plan::v2::db::{
        NewGrant, NewStep, check_add, grant_add, plan_open, step_add, timeline,
    };

    struct FakeDocs;
    impl DocsSource for FakeDocs {
        fn lookup(&self, library: &str, topic: &str) -> Result<(String, String), String> {
            Ok((
                "fake docs".into(),
                format!("{library} {topic}: use open_v2(path) since 2.0\nmore lines"),
            ))
        }
    }

    struct FakeScreen;
    impl ScreenDoer for FakeScreen {
        fn run(&self, browser: bool, job: &str) -> Result<String, String> {
            Ok(format!(
                "DONE: {} did {job}",
                if browser { "browser" } else { "screen" }
            ))
        }
    }

    struct Setup {
        db: Db,
        dir: tempfile::TempDir,
        plan_id: i64,
        step_id: i64,
        tools: RunTools,
    }

    fn setup() -> Setup {
        let db = Db::open_in_memory().unwrap();
        let dir = tempfile::tempdir().unwrap();
        let p = plan_open(&db, "proj", "PLAN.md", "Plan").unwrap();
        let mut brief = db::Brief {
            goal: "A shop with saved settings".into(),
            ..Default::default()
        };
        brief.not_doing.push("no own web server".into());
        db::plan_set_brief(&db, p.id, &brief).unwrap();
        let s = step_add(
            &db,
            p.id,
            &NewStep {
                number: "3".into(),
                title: "Settings page".into(),
                goal: "Settings are saved".into(),
                requirements: vec!["a form".into(), "saving".into()],
                ..Default::default()
            },
        )
        .unwrap();
        check_add(
            &db,
            p.id,
            Some(s.id),
            "command",
            &json!({"command": "echo saved-ok"}),
        )
        .unwrap();
        let tools = RunTools::new(db.clone(), dir.path(), "run1", s.id, "sess1")
            .unwrap()
            .with_docs(Box::new(FakeDocs))
            .with_screen(Box::new(FakeScreen));
        Setup {
            db,
            dir,
            plan_id: p.id,
            step_id: s.id,
            tools,
        }
    }

    /// Calls a tool through JSON-RPC, as the agent does.
    fn call(t: &mut RunTools, name: &str, args: Value) -> (String, bool) {
        let msg = json!({"jsonrpc": "2.0", "id": 1, "method": "tools/call", "params": {"name": name, "arguments": args}});
        let r = answer(t, &msg).unwrap();
        let res = &r["result"];
        (
            res["content"][0]["text"].as_str().unwrap_or("").to_string(),
            res["isError"].as_bool().unwrap_or(false),
        )
    }

    fn events(db: &Db, plan_id: i64) -> Vec<String> {
        timeline(db, plan_id, 0)
            .unwrap()
            .into_iter()
            .map(|e| e.event)
            .collect()
    }

    #[test]
    fn lists_the_run_tools() {
        let mut st = setup();
        let r = answer(
            &mut st.tools,
            &json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}),
        )
        .unwrap();
        let names: Vec<&str> = r["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec![
                "step_get",
                "notes_get",
                "index_get",
                "pieces_plan",
                "step_ready",
                "step_progress",
                "approach_name",
                "fact_add",
                "facts_search",
                "check_run",
                "grant_request",
                "step_blocked",
                "ask_judge",
                "diagnosis_write",
                "handover_write",
                "screen_do",
                "browser_do",
                "docs_lookup"
            ]
        );
        let init = answer(
            &mut st.tools,
            &json!({"jsonrpc": "2.0", "id": 0, "method": "initialize", "params": {}}),
        )
        .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "jagnar-run");
    }

    #[test]
    fn step_get_gives_brief_contract_handover_facts_checks_grants_in_order() {
        let mut st = setup();
        db::fact_add(
            &st.db,
            st.plan_id,
            None,
            "promise",
            "the settings table is named shop_settings",
            "3",
        )
        .unwrap();
        db::fact_add(&st.db, st.plan_id, None, "promise", "for another step", "9").unwrap();
        grant_add(
            &st.db,
            st.plan_id,
            &NewGrant {
                step_id: None,
                target_kind: "service",
                target: "php-fpm@basevm376",
                action: "restart",
                granted_by: "owner",
                why: "",
            },
        )
        .unwrap();
        call(
            &mut st.tools,
            "handover_write",
            json!({"goal_check": "saving settings", "next_action": "write the save handler"}),
        );
        let (text, e) = call(&mut st.tools, "step_get", json!({}));
        assert!(!e);
        let order = [
            "A shop with saved settings",
            "no own web server",
            "Step 3: Settings page",
            "Requirement 2: saving",
            "Next action: write the save handler",
            "shop_settings",
            "echo saved-ok",
            "restart service php-fpm@basevm376",
        ];
        let mut at = 0;
        for o in order {
            let i = text[at..]
                .find(o)
                .unwrap_or_else(|| panic!("{o} missing or out of order in:\n{text}"));
            at += i;
        }
        assert!(!text.contains("for another step"), "{text}");
    }

    // Slim runner step 5 (dirova run 2026-12-16: a 36k-character step brief, cut by the compressor and fetched back
    // whole): a step with a long history gets a short core, and each section comes whole when asked.
    #[test]
    fn step_get_gives_a_short_core_and_each_section_whole() {
        let mut st = setup();
        for i in 0..200 {
            db::fact_add(
                &st.db,
                st.plan_id,
                None,
                "found",
                &format!("fact number {i}: the shop's settings cache is rebuilt on every save of a product page"),
                "",
            )
            .unwrap();
        }
        db::fact_add(
            &st.db,
            st.plan_id,
            None,
            "promise",
            "the settings table is named shop_settings",
            "3",
        )
        .unwrap();
        let long =
            "the save handler writes through the cache and the cache must be cleared first; "
                .repeat(40);
        call(
            &mut st.tools,
            "handover_write",
            json!({"goal_check": long, "done_so_far": long, "in_progress": long, "tried_and_failed": long,
                   "next_action": "write the save handler", "traps": "the cache keeps old prices"}),
        );
        let full = super::super::handover::packet(&st.db, st.step_id).unwrap();
        assert!(full.len() > 20_000, "the history is long: {}", full.len());

        let (core, e) = call(&mut st.tools, "step_get", json!({}));
        assert!(!e, "{core}");
        assert!(
            core.len() < 12_000,
            "about 3k tokens at most: {} characters\n{core}",
            core.len()
        );
        for o in [
            "Step 3: Settings page",
            "echo saved-ok",
            "Next action: write the save handler",
            "Traps: the cache keeps old prices",
            "promise for step 3: the settings table is named shop_settings",
            "step_get(section=\"handover\")",
            "step_get(section=\"facts\")",
            "notes_get()",
        ] {
            assert!(core.contains(o), "{o} missing in:\n{core}");
        }
        assert!(!core.contains("fact number 7:"), "{core}");

        let (h, e) = call(&mut st.tools, "step_get", json!({"section": "handover"}));
        assert!(
            !e && h.contains(long.trim()) && h.contains("Next action: write the save handler"),
            "{h}"
        );
        let (f, e) = call(&mut st.tools, "step_get", json!({"section": "facts"}));
        assert!(
            !e && f.contains("fact number 0:") && f.contains("fact number 199:"),
            "{f}"
        );
        let (a, e) = call(&mut st.tools, "step_get", json!({"section": "all"}));
        assert!(!e);
        assert_eq!(a, full);
        let (n, e) = call(&mut st.tools, "step_get", json!({"section": "nothing"}));
        assert!(e && n.contains("no section"), "{n}");
    }

    #[test]
    fn ready_progress_and_facts() {
        let mut st = setup();
        let (t, e) = call(&mut st.tools, "step_ready", json!({}));
        assert!(e && t.contains("summary"));
        let (t, e) = call(
            &mut st.tools,
            "step_ready",
            json!({"summary": "settings page done", "claims": [{"claim": "saved", "proof": "check 1"}, {"claim": "fast"}]}),
        );
        assert!(!e && t.contains("no proof: fast"), "{t}");
        // A proof the runner cannot read is sent back at once, and nothing is recorded.
        let (t, e) = call(
            &mut st.tools,
            "step_ready",
            json!({"summary": "s", "claims": [{"claim": "saved", "proof": {"kind": "telepathy"}}]}),
        );
        assert!(e && t.contains("telepathy is not a kind of proof"), "{t}");
        call(
            &mut st.tools,
            "step_progress",
            json!({"line": "form written"}),
        );
        let (t, e) = call(
            &mut st.tools,
            "fact_add",
            json!({"kind": "promise", "text": "x"}),
        );
        assert!(e && t.contains("for_step"));
        // A decision keeps its reason.
        let (t, e) = call(
            &mut st.tools,
            "fact_add",
            json!({"kind": "decision", "text": "settings live in one JSON row"}),
        );
        assert!(e && t.contains("why"), "{t}");
        let (t, e) = call(
            &mut st.tools,
            "fact_add",
            json!({"kind": "decision", "text": "settings live in one JSON row", "why": "the page saves them together"}),
        );
        assert!(!e && t.contains("report lists it"), "{t}");
        let (t, _) = call(&mut st.tools, "facts_search", json!({"query": "JSON"}));
        assert!(t.contains("decided for you: settings live in one JSON row, because the page saves them together"), "{t}");
        assert_eq!(
            events(&st.db, st.plan_id),
            vec!["step_ready", "progress", "fact_added"]
        );
        // The step is not done by the agent's word.
        assert_eq!(
            db::step_get(&st.db, st.step_id).unwrap().status,
            db::Status::Open
        );
    }

    #[test]
    fn check_run_runs_the_steps_own_check() {
        let mut st = setup();
        let (t, e) = call(&mut st.tools, "check_run", json!({}));
        assert!(!e && t.contains("passed") && t.contains("saved-ok"), "{t}");
        let (t, e) = call(&mut st.tools, "check_run", json!({"check_id": 999}));
        assert!(e && t.contains("check_id"), "{t}");
        assert!(st.dir.path().exists());
    }

    #[test]
    fn check_run_on_a_copy_run_fetches_the_copys_server_as_the_runner_does() {
        let mut st = setup();
        check_add(
            &st.db,
            st.plan_id,
            Some(st.step_id),
            "command",
            &json!({"command": "echo fetch http://127.0.0.1:4300/menu.html"}),
        )
        .unwrap();
        let id = db::checks(&st.db, st.plan_id, Some(st.step_id))
            .unwrap()
            .last()
            .unwrap()
            .id;
        // Another run's move is not this run's.
        for (run, to) in [
            ("run0", "http://127.0.0.1:41000"),
            ("run1", "http://127.0.0.1:41863"),
        ] {
            db::timeline_add(
                &st.db,
                st.plan_id,
                Some(run),
                None,
                "runner",
                super::super::copysite::EVENT,
                "url checks go to the copy",
                &json!({"from": "http://127.0.0.1:4300", "to": to}),
            )
            .unwrap();
        }
        let (t, e) = call(&mut st.tools, "check_run", json!({"check_id": id}));
        assert!(
            !e && t.contains("fetch http://127.0.0.1:41863/menu.html"),
            "{t}"
        );
    }

    #[test]
    fn grant_requests_are_answered_by_the_rules_or_asked_once() {
        let mut st = setup();
        // Inside the project: always allowed, no question.
        let (t, e) = call(
            &mut st.tools,
            "grant_request",
            json!({"kind": "path", "target": st.dir.path().join("a.txt").to_string_lossy(), "action": "write", "why": "the page"}),
        );
        assert!(!e && t.contains("Already allowed"), "{t}");
        // Covered by a grant: restart covers reload and reading.
        grant_add(
            &st.db,
            st.plan_id,
            &NewGrant {
                step_id: None,
                target_kind: "service",
                target: "php-fpm",
                action: "restart",
                granted_by: "owner",
                why: "",
            },
        )
        .unwrap();
        let (t, e) = call(
            &mut st.tools,
            "grant_request",
            json!({"kind": "service", "target": "php8.3-fpm", "action": "stop", "why": "reload"}),
        );
        assert!(!e && t.contains("Already allowed"), "{t}");
        // A part the parser cannot read is never "already allowed": it is the plan's judge's question (step 49b).
        let (t, e) = call(
            &mut st.tools,
            "grant_request",
            json!({"kind": "program", "target": "node running inline code", "action": "run", "why": "prove a claim"}),
        );
        assert!(!e && t.contains("with the plan's judge"), "{t}");
        // New: asked once, then never again.
        let req = json!({"kind": "host", "target": "basevm999", "action": "write", "why": "deploy the page"});
        let (t, e) = call(&mut st.tools, "grant_request", req.clone());
        assert!(!e && t.contains("Asked once"), "{t}");
        let (t, _) = call(&mut st.tools, "grant_request", req);
        assert!(t.contains("Already asked"), "{t}");
        assert_eq!(db::blockers_open(&st.db, st.plan_id).unwrap().len(), 1);
        // Never: force-push.
        let (t, e) = call(
            &mut st.tools,
            "grant_request",
            json!({"kind": "repo", "target": "origin", "action": "rewrite", "why": "clean history"}),
        );
        assert!(e && t.contains("Never"), "{t}");
    }

    #[test]
    fn v12_a_blocker_with_no_tries_is_sent_back_once() {
        let mut st = setup();
        let blocked = json!({"kind": "owner_action", "need": "approve the 2FA prompt", "steps": ["open the phone", "tap Approve"]});
        let (t, e) = call(&mut st.tools, "step_blocked", blocked.clone());
        assert!(e && t.contains("Look it up first"), "{t}");
        assert!(db::blockers_open(&st.db, st.plan_id).unwrap().is_empty());
        // Sent back once only: the second call is taken.
        let (t, e) = call(&mut st.tools, "step_blocked", blocked);
        assert!(!e && t.contains("set aside"), "{t}");
        // A secret or money is taken at once, tries or not.
        let mut st = setup();
        let (_, e) = call(
            &mut st.tools,
            "step_blocked",
            json!({"kind": "secret", "need": "the SMTP password"}),
        );
        assert!(!e);
        let (_, e) = call(
            &mut st.tools,
            "step_blocked",
            json!({"kind": "money", "need": "a paid plan"}),
        );
        assert!(!e);
        // With tries named: taken at once.
        let (_, e) = call(
            &mut st.tools,
            "step_blocked",
            json!({"kind": "design_change", "need": "x", "tried": "the docs, a local test", "proposal": "Laragon serves the site"}),
        );
        assert!(!e);
        let (t, e) = call(
            &mut st.tools,
            "step_blocked",
            json!({"kind": "whatever", "need": "x", "tried": "y"}),
        );
        assert!(e && t.contains("kind is one of"), "{t}");
        assert_eq!(db::blockers_open(&st.db, st.plan_id).unwrap().len(), 3);
    }

    #[test]
    fn handover_needs_goal_check_and_next_action() {
        let mut st = setup();
        let (t, e) = call(
            &mut st.tools,
            "handover_write",
            json!({"done_so_far": "the form"}),
        );
        assert!(e && t.contains("Goal check and Next action"), "{t}");
        let (_, e) = call(
            &mut st.tools,
            "handover_write",
            json!({"goal_check": "g", "next_action": "n", "traps": "port 8080 is old"}),
        );
        assert!(!e);
        let (sess, body) = db::handover_latest(&st.db, st.step_id).unwrap().unwrap();
        assert_eq!(sess, "sess1");
        assert_eq!(body["traps"], "port 8080 is old");
    }

    #[test]
    fn screen_and_browser_jobs_give_text_back_and_are_noted() {
        let mut st = setup();
        let (t, e) = call(
            &mut st.tools,
            "browser_do",
            json!({"job": "read the title"}),
        );
        assert!(!e && t == "DONE: browser did read the title", "{t}");
        let (t, e) = call(&mut st.tools, "screen_do", json!({"job": "open Notes"}));
        assert!(!e && t == "DONE: screen did open Notes", "{t}");
        let (t, e) = call(&mut st.tools, "screen_do", json!({}));
        assert!(e && t.contains("Say what to do"), "{t}");
        let names: Vec<String> = definitions()
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["name"].as_str().unwrap().to_string())
            .collect();
        assert!(names.contains(&"screen_do".into()) && names.contains(&"browser_do".into()));
        let piece: Vec<String> = piece_definitions()
            .as_array()
            .unwrap()
            .iter()
            .map(|d| d["name"].as_str().unwrap().to_string())
            .collect();
        assert!(piece.contains(&"browser_do".into()));
    }

    #[test]
    fn docs_lookup_keeps_a_fact() {
        let mut st = setup();
        let (t, e) = call(
            &mut st.tools,
            "docs_lookup",
            json!({"library": "rusqlite", "topic": "open"}),
        );
        assert!(!e && t.contains("open_v2"), "{t}");
        let facts = db::facts(&st.db, st.plan_id).unwrap();
        assert!(
            facts[0].text.contains("docs for rusqlite (open)") && facts[0].text.contains("open_v2"),
            "{:?}",
            facts[0]
        );
    }

    #[test]
    fn the_server_entry_names_the_run_and_step() {
        let e = server_entry(
            Path::new("/app/jagnar"),
            Path::new("/p"),
            Path::new("/d/jagnar.db"),
            "r1",
            7,
            "s1",
        );
        assert_eq!(
            e["args"],
            json!([
                "--mcp-run",
                "/p",
                "--db",
                "/d/jagnar.db",
                "--run",
                "r1",
                "--step",
                "7",
                "--session",
                "s1"
            ])
        );
    }
}
