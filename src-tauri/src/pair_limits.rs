//! PLAN-ACCOUNT-DEVICES 10: pairing is for other people's machines. Your own devices reach each other through your
//! Jagnar account (account_list.rs, steps 5-9); a pairing is how someone else's computer (a client's PC) reaches this
//! one. Such a pairing can be limited to chosen projects: the paired computer then sees only those in the project list
//! and every call it makes must name one of them; anything that reaches beyond a project (other projects, settings,
//! the Inbox, accounts, other machines, this machine's own commands) is refused. A pairing kept before this (no limit
//! kept) reaches every project as it always did, and sessions of your own account's devices are never limited.
//!
//! PLAN-ACCOUNT-DEVICES 13: a limit shares a project's files and versions, never this computer. A terminal, a pipe, an
//! agent, a check command or a write into the project's `.git` folder (its hooks and config run on the next git call)
//! would each run any program as this computer's user, which reaches every project, the data folder and this device's
//! own key, so a limited pairing gets none of them. A pairing that needs them is given every project (no limit), which
//! the Remote access panel says plainly is the whole computer.
//!
//! Later (collaborate mode, several people in one project): the limit is the place to grow a per-project role (look
//! only, or work), so one project can be shared with several paired people at once; nothing here assumes one person.

use serde_json::Value;
use std::collections::HashSet;

/// Calls a limited pairing may always make: the greeting and the project list (cut down to its projects, `filter`).
const ALWAYS: [&str; 4] = ["hello", "projects_list", "projects_watch", "term_shells"];

/// Calls on a terminal, pipe or port by its id: allowed on the ones this connection opened itself (in one of its
/// projects).
const OWN_OPENED: [&str; 10] = [
    "term_write",
    "term_resize",
    "term_detach",
    "term_attach",
    "term_kill",
    "pipe_send",
    "pipe_stop",
    "port_send",
    "port_close",
    "browser_live_stop",
];

/// Calls that work inside the project they name (`projectId`): its files and versions. A call not listed here is
/// refused even when it names a shared project, so naming one never opens anything else. Terminals, pipes, agents,
/// check commands, agent settings, plan runs, project secrets and running as administrator stay the owner's (step 13:
/// each one runs programs as this computer's user).
const PROJECT_SCOPED: [&str; 45] = [
    "files_list_dir",
    "files_list_all",
    "files_read",
    "files_watch",
    "files_read_part",
    "files_create",
    "files_rename",
    "files_trash",
    "files_write",
    "files_search",
    "files_replace",
    "files_markdown",
    "files_plans",
    "files_changed_since",
    "files_log_append",
    "snapshots_take",
    "snapshots_changes",
    "drafts_list",
    "drafts_drop",
    "plan_data_set",
    "index_find",
    "index_outline",
    "agent_config_list",
    "agent_config_read",
    "git_status",
    "git_diff",
    "git_stage",
    "git_revert",
    "git_versions",
    "git_set_index",
    "git_unstage",
    "git_stage_all",
    "git_commit",
    "git_sync",
    "git_branches",
    "git_switch",
    "git_stashes",
    "git_stash",
    "git_log",
    "git_show",
    "git_blame",
    "agent_sessions",
    "agent_file_history",
    "runs_save",
    "runs_list",
];

/// Calls on an agent session by its id that only read it (a session of a shared project, started by the owner): sending
/// it words, answers or grants would make it run programs, so those are refused (step 13).
const SESSION_READ: [&str; 7] = [
    "agent_session_events",
    "agent_session_times",
    "agent_session_page",
    "agent_session_pictures",
    "agent_session_picture",
    "agent_watch",
    "agent_unwatch",
];

/// Calls that write files at the paths they name (`path`, `from`, `to`): never into the project's `.git` folder.
const FILE_WRITES: [&str; 4] = ["files_write", "files_create", "files_rename", "files_trash"];

/// Whether a project path reaches into its `.git` folder (whatever the letter case, with Windows' trailing dots and
/// spaces, or its short name `GIT~1`), where hooks and config run programs on the next git call.
fn into_git(path: &str) -> bool {
    path.split(['/', '\\']).any(|part| {
        let p = part.trim_end_matches(['.', ' ']).to_ascii_lowercase();
        p == ".git" || (p.starts_with("git~") && p.len() > 4)
    })
}

/// Calls that name their project by `id` and only touch that project's place in the list.
const PROJECT_BY_ID: [&str; 1] = ["projects_touch"];

/// Why a limited pairing's call was refused.
pub fn refusal() -> String {
    "This computer shares only some of its projects with you, and this is not one of them.".into()
}

/// Whether a computer paired with the projects `allowed` may make the call `cmd` with `args`. `opened` holds what this
/// connection opened (terminals, pipes, ports); `project_of_session` gives the project of an agent session.
pub fn allows(
    cmd: &str,
    args: &Value,
    allowed: &[String],
    opened: &HashSet<String>,
    project_of_session: &dyn Fn(&str) -> Option<String>,
) -> Result<(), String> {
    let text = |k: &str| args[k].as_str().unwrap_or("").trim().to_string();
    let shared = |id: &str| !id.is_empty() && allowed.iter().any(|a| a == id);
    let project = text("projectId");
    // Every other project a call names (a secret copied from another project) must be shared too.
    let others_shared = args.as_object().is_none_or(|o| {
        o.iter()
            .filter(|(k, _)| k.ends_with("ProjectId"))
            .all(|(_, v)| {
                v.as_str()
                    .is_none_or(|id| id.trim().is_empty() || shared(id.trim()))
            })
    });
    let git_write =
        FILE_WRITES.contains(&cmd) && ["path", "from", "to"].iter().any(|k| into_git(&text(k)));
    let ok = if !others_shared || git_write {
        false
    } else if PROJECT_SCOPED.contains(&cmd) {
        shared(&project)
    } else if ALWAYS.contains(&cmd) {
        true
    } else if PROJECT_BY_ID.contains(&cmd) {
        shared(&text("id"))
    } else if OWN_OPENED.contains(&cmd) {
        let id = text("id");
        !id.is_empty() && opened.contains(&id)
    } else if SESSION_READ.contains(&cmd) && !text("sessionId").is_empty() {
        project_of_session(&text("sessionId")).is_some_and(|p| shared(&p))
    } else {
        false
    };
    if ok { Ok(()) } else { Err(refusal()) }
}

/// The answer a limited pairing gets: the project list holds only its projects.
pub fn filter(cmd: &str, allowed: &[String], out: Value) -> Value {
    if !matches!(cmd, "projects_list" | "projects_watch") {
        return out;
    }
    match out {
        Value::Array(list) => Value::Array(
            list.into_iter()
                .filter(|p| {
                    p["id"]
                        .as_str()
                        .is_some_and(|id| allowed.iter().any(|a| a == id))
                })
                .collect(),
        ),
        other => other,
    }
}

/// The projects a limit keeps, as the window sends them: a list of project ids (duplicates and blanks dropped), or
/// null for every project.
pub fn read_limit(v: &Value) -> Result<Option<Vec<String>>, String> {
    match v {
        Value::Null => Ok(None),
        Value::Array(a) => {
            let mut out: Vec<String> = Vec::new();
            for x in a {
                let id = x
                    .as_str()
                    .ok_or("A project limit lists project ids.")?
                    .trim()
                    .to_string();
                if !id.is_empty() && !out.contains(&id) {
                    out.push(id);
                }
            }
            Ok(Some(out))
        }
        _ => Err("A project limit lists project ids, or is empty for every project.".into()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn allowed() -> Vec<String> {
        vec!["p-shared".into()]
    }

    fn check(cmd: &str, args: Value) -> bool {
        let opened: HashSet<String> = ["t-mine".to_string()].into();
        let session = |id: &str| match id {
            "s-shared" => Some("p-shared".to_string()),
            "s-other" => Some("p-other".to_string()),
            _ => None,
        };
        allows(cmd, &args, &allowed(), &opened, &session).is_ok()
    }

    #[test]
    fn calls_in_a_shared_project_pass_and_others_are_refused() {
        assert!(check(
            "files_read",
            json!({"projectId": "p-shared", "path": "a"})
        ));
        assert!(!check(
            "files_read",
            json!({"projectId": "p-other", "path": "a"})
        ));
        assert!(!check("agent_start", json!({"projectId": "p-other"})));
        // A call that names another project too needs that one shared as well.
        assert!(!check(
            "files_read",
            json!({"projectId": "p-shared", "fromProjectId": "p-other"})
        ));
        // Naming a shared project opens nothing beyond it: a call that does not work inside it is still refused.
        for cmd in [
            "remote_call",
            "settings_set",
            "host_run",
            "run_as_admin",
            "secrets_names",
            "secrets_copy",
            "plan_run_start",
            "inbox_list",
        ] {
            assert!(
                !check(cmd, json!({"projectId": "p-shared"})),
                "{cmd} with a shared project should still be refused"
            );
        }
        let e = allows(
            "git_status",
            &json!({"projectId": "p-other"}),
            &allowed(),
            &HashSet::new(),
            &|_| None,
        )
        .unwrap_err();
        assert!(e.contains("shares only some"), "{e}");
    }

    /// PLAN-ACCOUNT-DEVICES 13: a limited pairing shares files and versions, never the computer: nothing that runs a
    /// program as this computer's user passes, even in a shared project.
    #[test]
    fn a_limited_pairing_runs_no_programs_even_in_a_shared_project() {
        for cmd in [
            "term_spawn",
            "pipe_start",
            "agent_start",
            "checks_run",
            "agent_config_write",
            "setup_install_start",
        ] {
            assert!(
                !check(cmd, json!({"projectId": "p-shared", "command": "id"})),
                "{cmd} should be refused"
            );
        }
        // An agent session of a shared project (the owner's) can be read, never driven.
        assert!(check(
            "agent_session_page",
            json!({"sessionId": "s-shared"})
        ));
        assert!(check("agent_watch", json!({"sessionId": "s-shared"})));
        for cmd in [
            "agent_respond",
            "agent_question",
            "agent_configure",
            "agent_grants",
            "agent_interrupt",
            "agent_handover",
        ] {
            assert!(
                !check(cmd, json!({"sessionId": "s-shared", "text": "run id"})),
                "{cmd} should be refused"
            );
        }
        // Files of a shared project are written, but never its .git folder (hooks and config run programs).
        assert!(check(
            "files_write",
            json!({"projectId": "p-shared", "path": "src/a.js", "text": "x"})
        ));
        assert!(check(
            "files_read",
            json!({"projectId": "p-shared", "path": ".git/config"})
        ));
        for (cmd, args) in [
            (
                "files_write",
                json!({"projectId": "p-shared", "path": ".git/config", "text": "x"}),
            ),
            (
                "files_write",
                json!({"projectId": "p-shared", "path": ".GIT/hooks/pre-commit"}),
            ),
            (
                "files_write",
                json!({"projectId": "p-shared", "path": "sub\\.git.\\config"}),
            ),
            (
                "files_write",
                json!({"projectId": "p-shared", "path": "GIT~1/config"}),
            ),
            (
                "files_create",
                json!({"projectId": "p-shared", "path": ".git/hooks/post-checkout"}),
            ),
            (
                "files_rename",
                json!({"projectId": "p-shared", "from": "hook.sh", "to": ".git/hooks/pre-commit"}),
            ),
            (
                "files_rename",
                json!({"projectId": "p-shared", "from": ".git/config", "to": "c"}),
            ),
            (
                "files_trash",
                json!({"projectId": "p-shared", "path": ".git"}),
            ),
        ] {
            assert!(!check(cmd, args.clone()), "{cmd} {args} should be refused");
        }
        assert!(!into_git(".github/workflows/a.yml") && !into_git(".gitignore"));
    }

    #[test]
    fn calls_beyond_a_project_are_refused() {
        for cmd in [
            "settings_get",
            "inbox_list",
            "remote_call",
            "servers_list",
            "relay_status",
            "account_devices",
            "host_run",
            "projects_add",
            "projects_remove",
            "secrets_names",
            "term_spawn",
        ] {
            assert!(!check(cmd, json!({})), "{cmd} should be refused");
        }
        // A project's place in the list by its id: only a shared one.
        assert!(check("projects_touch", json!({"id": "p-shared"})));
        assert!(!check("projects_touch", json!({"id": "p-other"})));
        assert!(!check("projects_remove", json!({"id": "p-shared"})));
    }

    #[test]
    fn the_greeting_and_the_list_pass_and_the_list_holds_only_shared_projects() {
        assert!(check("hello", json!({})));
        assert!(check("projects_list", json!({})));
        let list =
            json!([{"id": "p-shared", "name": "Shared"}, {"id": "p-other", "name": "Other"}]);
        assert_eq!(
            filter("projects_list", &allowed(), list.clone()),
            json!([{"id": "p-shared", "name": "Shared"}])
        );
        assert_eq!(
            filter("projects_watch", &allowed(), list.clone()),
            json!([{"id": "p-shared", "name": "Shared"}])
        );
        assert_eq!(filter("files_read", &allowed(), list.clone()), list);
        // Nothing shared: an empty list.
        assert_eq!(filter("projects_list", &[], list), json!([]));
    }

    #[test]
    fn own_terminals_and_sessions_of_shared_projects_pass() {
        assert!(check("term_write", json!({"id": "t-mine", "data": "ls"})));
        assert!(!check(
            "term_write",
            json!({"id": "t-someone", "data": "ls"})
        ));
        assert!(!check("term_kill", json!({})));
        assert!(check(
            "agent_session_events",
            json!({"sessionId": "s-shared"})
        ));
        assert!(!check(
            "agent_session_events",
            json!({"sessionId": "s-other"})
        ));
        assert!(!check("agent_stop", json!({"sessionId": "s-unknown"})));
    }

    /// Every call listed as working inside a project really reads the project it names (its arm in the master's
    /// dispatch uses `projectId`), so the list cannot let a global call through by a name in it.
    #[test]
    fn every_project_call_reads_its_project() {
        let src = include_str!("master.rs");
        for cmd in PROJECT_SCOPED {
            let quoted = format!("\"{cmd}\"");
            let at = src
                .lines()
                .position(|l| {
                    let t = l.trim_start();
                    l.len() - t.len() == 12
                        && (t.starts_with(&quoted) || t.starts_with(&format!("| {quoted}")))
                        && l.contains(&quoted)
                })
                .unwrap_or_else(|| panic!("{cmd} is not a command of the master"));
            let arm: Vec<&str> = src
                .lines()
                .skip(at)
                .enumerate()
                .take_while(|(i, l)| {
                    *i == 0 || {
                        let t = l.trim_start();
                        !(l.len() - t.len() == 12 && (t.starts_with('"') || t.starts_with("c if")))
                    }
                })
                .map(|(_, l)| l)
                .collect();
            let arm = arm.join("\n");
            assert!(
                arm.contains("projectId") || arm.contains("root(args)"),
                "{cmd} does not read the project it names"
            );
        }
    }

    #[test]
    fn a_limit_reads_from_ids_or_null() {
        assert_eq!(read_limit(&Value::Null).unwrap(), None);
        assert_eq!(
            read_limit(&json!(["a", " a ", "", "b"])).unwrap(),
            Some(vec!["a".to_string(), "b".to_string()])
        );
        assert_eq!(read_limit(&json!([])).unwrap(), Some(vec![]));
        assert!(read_limit(&json!("a")).is_err());
        assert!(read_limit(&json!([1])).is_err());
    }
}
