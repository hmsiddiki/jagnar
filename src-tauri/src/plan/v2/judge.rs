//! The gate's Judge as a real model (PLAN-RUNNER-V2 step 34): a command the parser does not know is read by the run's
//! small model into the gate's own shape (`commands::Op`s). The model only reads; the verdict stays the gate's
//! (`Gate::ops`, the grants and the never-list), and what code can read inside the command counts whatever the model
//! says (`grants::hidden_ops`).
//!
//! The run's model asker is borrowed for the run (`&dyn RunEnv`), while the gate's judge lives in a session table.
//! So the judge owns only a channel: the step's turn serves it from a scoped thread that borrows the run, and once
//! the turn ends the channel closes and the judge answers "can't tell" (the owner is asked, as with no model).

use super::commands::{Action, Kind, Op};
use super::grants::Judge;
use crate::plan::env::RunEnv;
use crate::plan::turn::TurnSetup;
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{Receiver, RecvTimeoutError, Sender, channel};
use std::time::Duration;

/// One command to read and where its answer goes.
pub type Ask = (String, Sender<Option<Vec<Op>>>);

/// The longest a tool request waits for a reading; past it the owner is asked.
const WAIT: Duration = Duration::from_secs(150);

/// A judge that hands each command to the turn's reader thread.
pub struct ModelJudge {
    tx: Sender<Ask>,
}

impl ModelJudge {
    pub fn new(tx: Sender<Ask>) -> ModelJudge {
        ModelJudge { tx }
    }
}

impl Judge for ModelJudge {
    fn read(&self, command: &str) -> Option<Vec<Op>> {
        let (back, answer) = channel();
        self.tx.send((command.to_string(), back)).ok()?;
        answer.recv_timeout(WAIT).ok().flatten()
    }
}

/// Answers the judge's asks with `read` until `done` is set (checked between asks) or every judge is gone.
pub fn serve(rx: Receiver<Ask>, done: &AtomicBool, mut read: impl FnMut(&str) -> Option<Vec<Op>>) {
    loop {
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok((command, back)) => {
                let _ = back.send(read(&command));
            }
            Err(RecvTimeoutError::Timeout) if done.load(Ordering::SeqCst) => return,
            Err(RecvTimeoutError::Timeout) => {}
            Err(RecvTimeoutError::Disconnected) => return,
        }
    }
}

/// A judge for the runner's own commands (claim proofs, a finding's reproduction), asked on the run's thread where
/// the model asker is at hand. It keeps each reading per command text and what it read, for the timeline.
pub struct Direct<'a> {
    env: &'a dyn RunEnv,
    setup: &'a TurnSetup,
    model: String,
    root: std::path::PathBuf,
    readings: std::sync::Mutex<Vec<Reading>>,
}

impl<'a> Direct<'a> {
    pub fn new(env: &'a dyn RunEnv, setup: &'a TurnSetup, model: &str, root: &Path) -> Direct<'a> {
        Direct {
            env,
            setup,
            model: model.to_string(),
            root: root.to_path_buf(),
            readings: Default::default(),
        }
    }

    /// What it read, in order (taken).
    pub fn take(&self) -> Vec<Reading> {
        std::mem::take(&mut *self.readings.lock().unwrap_or_else(|e| e.into_inner()))
    }
}

impl Judge for Direct<'_> {
    fn read(&self, command: &str) -> Option<Vec<Op>> {
        if let Some(r) = self
            .readings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .iter()
            .find(|r| r.command == command)
        {
            return r.ops.clone();
        }
        let r = read(self.env, self.setup, &self.model, &self.root, command);
        let ops = r.ops.clone();
        self.readings
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .push(r);
        ops
    }
}

/// One reading, for the timeline.
#[derive(Clone, Debug, PartialEq)]
pub struct Reading {
    pub command: String,
    /// Who read it (the model), or why nobody could.
    pub by: String,
    /// None: the model could not tell (or did not answer); the gate asks the owner.
    pub ops: Option<Vec<Op>>,
    pub cost: f64,
}

impl Reading {
    /// The timeline line: "read by <model>: ops ...".
    pub fn line(&self) -> String {
        match &self.ops {
            Some(ops) => format!(
                "`{}` read by {}: {}",
                self.command,
                self.by,
                ops.iter()
                    .map(|o| o.to_string())
                    .collect::<Vec<_>>()
                    .join("; ")
            ),
            None => format!(
                "`{}` could not be read by {}; the owner is asked",
                self.command, self.by
            ),
        }
    }
}

const SYSTEM: &str = "You read one shell command for a safety gate. You never judge whether it is allowed; you \
only say what it does. Answer with JSON only: {\"ops\": [{\"kind\": \"...\", \"target\": \"...\", \"action\": \
\"...\", \"host\": null}]}. kind is one of path, host, url, service, database, repo, container, process, package, \
program. action is one of read, run, write, restart, stop, deploy, delete, rewrite, send. List every effect: each \
file or folder it reads, writes or deletes (the path as written, or absolute), each address it reaches, each \
service, database, repository, container or process it changes, each program it starts, and anything it sends to \
people. host is the machine it acts on when that is not this one, else null. A command that calls a cloud or \
online service (an API, a hosted database, a payment, an app store) acts on that service: kind url, its address as \
host. Uploading, publishing, releasing or deploying anything is action deploy. Changing users, accounts, logins, \
passwords, access keys or permissions is {\"kind\": \"service\", \"target\": \"accounts\", \"action\": \"write\"}. \
Action send is only for mail, chat or other messages to people; downloading or fetching is read. Mail or \
payments sent to a site or mail catcher on this machine (localhost) are {\"kind\": \"url\", \"action\": \"write\", \
\"host\": null}. \
Leave nothing out. When you cannot tell what the command does, answer {\"ops\": null}.";

/// Asks the run's small model to read `command`.
pub fn read(
    env: &dyn RunEnv,
    setup: &TurnSetup,
    model: &str,
    root: &Path,
    command: &str,
) -> Reading {
    let prompt = format!(
        "Project folder (the command runs here): {}\n\nCommand:\n```\n{command}\n```",
        root.display()
    );
    match super::handover::ask_small(
        env,
        setup,
        model,
        SYSTEM,
        "Runner: gate reads a command",
        &prompt,
    ) {
        Ok((by, text, cost)) => Reading {
            command: command.to_string(),
            ops: parse_ops(&text),
            by,
            cost,
        },
        Err(e) => Reading {
            command: command.to_string(),
            by: e,
            ops: None,
            cost: 0.0,
        },
    }
}

/// The ops in a model's answer. Any item that does not fit the shape makes the whole answer unreadable: a partial
/// reading could leave out the one effect that matters.
pub fn parse_ops(answer: &str) -> Option<Vec<Op>> {
    let v = crate::plan::js::json_in(answer)?;
    let items = v.get("ops")?.as_array()?;
    let mut out = Vec::new();
    for it in items {
        let kind = Kind::parse(it.get("kind")?.as_str()?)?;
        let mut action = Action::parse(it.get("action")?.as_str()?)?;
        // "Send" is mail or messages to people (never during a run); a model saying it of an address means a call
        // to that service, which still needs a grant.
        if kind == Kind::Url && action == Action::Send {
            action = Action::Deploy;
        }
        // "Rewrite" is a repository's history; a model saying it of a file means the file is written over.
        if kind == Kind::Path && action == Action::Rewrite {
            action = Action::Write;
        }
        let target = it.get("target")?.as_str()?.trim();
        if target.is_empty() {
            return None;
        }
        let host = match it.get("host") {
            None | Some(Value::Null) => None,
            Some(Value::String(h)) if h.trim().is_empty() => None,
            Some(Value::String(h)) => Some(h.trim().to_string()),
            _ => return None,
        };
        out.push(Op {
            kind,
            target: target.to_string(),
            action,
            host,
        });
    }
    Some(out)
}

#[cfg(test)]
#[path = "judge_table.rs"]
mod table;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;

    #[test]
    fn a_models_answer_is_read_into_ops_or_not_at_all() {
        let ops = parse_ops(
            "```json\n{\"ops\": [{\"kind\": \"file\", \"target\": \"package.json\", \"action\": \"read\", \
             \"host\": null}, {\"kind\": \"path\", \"target\": \"out.json\", \"action\": \"write\"}]}\n```",
        )
        .unwrap();
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[0].kind, Kind::Path);
        assert_eq!(ops[1].action, Action::Write);
        // Can't tell, an unknown kind or a missing target: no reading, so the owner is asked.
        assert_eq!(parse_ops("{\"ops\": null}"), None);
        assert_eq!(
            parse_ops(
                "{\"ops\": [{\"kind\": \"galaxy\", \"target\": \"x\", \"action\": \"read\"}]}"
            ),
            None
        );
        assert_eq!(
            parse_ops("{\"ops\": [{\"kind\": \"path\", \"target\": \"\", \"action\": \"read\"}]}"),
            None
        );
        assert_eq!(parse_ops("it reads a file"), None);
    }

    /// A model reading an inline `php -r` file edit as "rewrite path X" means a file written over, not a history
    /// rewrite (a never part): a file is written, and a repository is still rewritten.
    #[test]
    fn a_models_rewrite_of_a_file_is_a_write() {
        let ops = parse_ops(
            "{\"ops\": [{\"kind\": \"path\", \"target\": \"tests/test-otp-modal.php\", \"action\": \"rewrite\"}, \
             {\"kind\": \"repo\", \"target\": \"origin\", \"action\": \"rewrite\"}]}",
        )
        .unwrap();
        assert_eq!(ops[0].action, Action::Write);
        assert_eq!(ops[1].action, Action::Rewrite);
    }

    /// The judge owns only a channel: it is answered while the turn serves it, and once the turn is over it answers
    /// "can't tell" at once (no hang, no model).
    #[test]
    fn the_judge_is_answered_while_the_turn_serves_it_and_not_after() {
        let (tx, rx) = channel::<Ask>();
        let judge = Arc::new(ModelJudge::new(tx));
        let done = AtomicBool::new(false);
        let asked = std::sync::Mutex::new(Vec::<String>::new());
        std::thread::scope(|s| {
            s.spawn(|| {
                serve(rx, &done, |c| {
                    asked.lock().unwrap().push(c.to_string());
                    Some(vec![Op {
                        kind: Kind::Path,
                        target: "out.json".into(),
                        action: Action::Write,
                        host: None,
                    }])
                })
            });
            let j = judge.clone();
            let got = std::thread::spawn(move || j.read("jq . a.json > out.json"))
                .join()
                .unwrap();
            assert_eq!(got.unwrap()[0].target, "out.json");
            done.store(true, Ordering::SeqCst);
        });
        assert_eq!(*asked.lock().unwrap(), vec!["jq . a.json > out.json"]);
        assert_eq!(judge.read("jq . b.json"), None);
    }
}
