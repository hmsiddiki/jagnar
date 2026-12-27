//! O1 (f) login gates: a plain code editor works without an account; what goes beyond it needs this machine signed
//! in to a Jagnar account (free). Checked in the core for calls from the window and the command line, and in the app
//! for the window's own links to other machines. Agent-neutral: the agent chat is gated whichever agent answers.
//!
//! Never a lock-out by accident: a sign-in kept on the machine counts while the site cannot be reached (only a real
//! sign-out ends it), and what is already running is never cut off: only new starts are refused, and stopping
//! something always works.

use serde_json::Value;

/// The start of a refusal; the window shows a "Sign in to use ..." card for it instead of an error.
pub const NEEDS_SIGN_IN: &str = "Needs sign-in (";

/// What a gated call is for (named in the refusal, so the window says what signing in gives).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Feature {
    /// The agent chat: a new message or turn to any agent, and the free model that picks for it.
    Agent,
    /// Starting a plan run.
    Plans,
    /// Connecting to other machines and servers, pairing them, and working on them.
    Machines,
    /// O4: the voice assistant (turning it on, listening, speaking).
    Voice,
    /// Tasks and timers: making or changing a task, running one, and the master starting at boot to run them. Looking
    /// at them, pausing, removing and stopping one stay free; a signed-out master holds its due tasks until sign-in.
    Tasks,
}

impl Feature {
    pub fn key(self) -> &'static str {
        match self {
            Feature::Agent => "agent",
            Feature::Plans => "plans",
            Feature::Machines => "machines",
            Feature::Voice => "voice",
            Feature::Tasks => "tasks",
        }
    }

    fn what(self) -> &'static str {
        match self {
            Feature::Agent => "the agent chat",
            Feature::Plans => "plan runs",
            Feature::Machines => "other machines and servers",
            Feature::Voice => "the voice assistant",
            Feature::Tasks => "tasks and timers",
        }
    }
}

/// The refusal for a gated call: `Needs sign-in (agent): ...`.
pub fn refusal(f: Feature) -> String {
    format!(
        "{NEEDS_SIGN_IN}{}): Sign in to your Jagnar account to use {}. The account is free; the code editor works without it. From a terminal: jagnar-master login.",
        f.key(),
        f.what()
    )
}

/// Calls that stop or settle something already running: never refused, wherever they go.
fn stops(cmd: &str) -> bool {
    matches!(
        cmd,
        "agent_stop"
            | "agent_interrupt"
            | "agent_cancel_wait"
            | "agent_respond"
            | "plan_run_stop"
            | "plan_run_pause"
            | "plan_run_interrupt"
            | "term_kill"
            | "term_detach"
            | "pipe_stop"
            | "port_close"
            | "browser_live_stop"
            | "remote_disconnect"
            | "remote_unpair"
    )
}

/// The innermost call of a `remote_call` (it can carry another along a path of masters).
fn innermost<'a>(mut cmd: &'a str, mut args: &'a Value) -> &'a str {
    while cmd == "remote_call" {
        match args["cmd"].as_str() {
            Some(c) => {
                cmd = c;
                args = &args["args"];
            }
            None => break,
        }
    }
    cmd
}

/// What a call to this machine needs sign-in for, if anything.
pub fn feature_of(cmd: &str, args: &Value) -> Option<Feature> {
    match cmd {
        "agent_start" | "core_decide" => Some(Feature::Agent),
        "plan_run_start" | "plan_run_start_kept" | "plan_run_finish" => Some(Feature::Plans),
        "remote_connect" | "remote_pair" | "relay_pair_start" => Some(Feature::Machines),
        "remote_call" if !stops(innermost(cmd, args)) => Some(Feature::Machines),
        "voice_listen" | "voice_speak" | "voice_try" | "voice_think" | "voice_answer"
        | "voice_look" | "voice_warm" | "voice_dictate" | "voice_pc" | "voice_search"
        | "web_read" | "web_research_start" | "voice_meaning" | "voice_meaning_warm"
        | "voice_see" | "voice_act" | "voice_do" | "voice_do_answer" | "voice_do_code"
        | "screen_sign_in" | "screen_fill_card" | "live_start" => Some(Feature::Voice),
        "voice_admin" if args["on"] == true => Some(Feature::Voice),
        // PLAN-SELF 5: the voice reaching another machine is work there; turning the voice on by a spoken change too.
        "voice_machine_files" | "voice_machine_run" => Some(Feature::Machines),
        "voice_settings_set" if args["key"] == "voice.on" && args["value"] == true => {
            Some(Feature::Voice)
        }
        "skills_practice" | "skills_watch_start" | "skills_watch_stop" => Some(Feature::Voice),
        "voice_set" if args["values"]["on"] == true => Some(Feature::Voice),
        "tasks_add" | "tasks_update" | "tasks_run_now" | "tasks_resume" | "tasks_snooze"
        | "tasks_sending_test" | "tasks_restart" => Some(Feature::Tasks),
        "tasks_service_set" if args["on"] == true => Some(Feature::Tasks),
        _ => None,
    }
}

/// What a call the window sends straight to another machine needs: any work there needs sign-in, stopping excepted.
pub fn feature_elsewhere(cmd: &str, args: &Value) -> Option<Feature> {
    if stops(innermost(cmd, args)) || cmd == "hello" {
        None
    } else {
        Some(Feature::Machines)
    }
}

/// The refusal for a voice command that came from anywhere but this machine's own window or command line.
pub const OWN_WINDOW_ONLY: &str =
    "Only this computer's own Jagnar window can ask its voice for that (machines and settings).";

/// PLAN-SELF 5: the voice's Jagnar commands: answered only for this machine's own window or command line (the spoken
/// yes for a change is asked in that window), never for another device, a paired computer or another master's link.
pub fn own_window_only(cmd: &str) -> bool {
    matches!(
        cmd,
        "voice_machines"
            | "voice_machine_files"
            | "voice_machine_run"
            | "voice_help"
            | "voice_settings_get"
            | "voice_settings_check"
            | "voice_settings_set"
    )
}

/// Whether a refusal (as the window gets it) is a sign-in gate.
pub fn is_refusal(e: &str) -> bool {
    e.starts_with(NEEDS_SIGN_IN)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_editor_is_free_and_what_goes_beyond_it_is_gated() {
        for free in [
            "files_read",
            "files_write",
            "term_spawn",
            "git_commit",
            "projects_add",
            "index_find",
            "agent_sessions",
            "agent_session_events",
            "plan_run_state",
            "inbox_list",
            "settings_set",
            "account_begin",
            "tasks_list",
            "tasks_runs",
            "tasks_pause",
            "tasks_remove",
            "tasks_stop",
            "tasks_service_get",
        ] {
            assert_eq!(feature_of(free, &json!({})), None, "{free}");
        }
        assert_eq!(feature_of("agent_start", &json!({})), Some(Feature::Agent));
        for gated in [
            "tasks_add",
            "tasks_update",
            "tasks_run_now",
            "tasks_restart",
            "tasks_resume",
            "tasks_snooze",
        ] {
            assert_eq!(
                feature_of(gated, &json!({})),
                Some(Feature::Tasks),
                "{gated}"
            );
        }
        assert_eq!(
            feature_of("tasks_service_set", &json!({"on": true})),
            Some(Feature::Tasks)
        );
        assert_eq!(feature_of("tasks_service_set", &json!({"on": false})), None);
        assert_eq!(feature_of("core_decide", &json!({})), Some(Feature::Agent));
        // O4: talking to the voice and turning it on need sign-in; looking at it, turning it off and stopping it do not.
        assert_eq!(feature_of("voice_listen", &json!({})), Some(Feature::Voice));
        assert_eq!(feature_of("voice_speak", &json!({})), Some(Feature::Voice));
        assert_eq!(
            feature_of("voice_set", &json!({"values": {"on": true}})),
            Some(Feature::Voice)
        );
        for free in [
            "voice_status",
            "voice_follow",
            "voice_stop",
            "voice_mute",
            "voice_self_brief",
            "voice_machines",
            "voice_help",
            "voice_settings_get",
            "voice_settings_check",
            "voice_settings_set",
        ] {
            assert_eq!(feature_of(free, &json!({})), None, "{free}");
        }
        // PLAN-SELF 5: the voice on another machine needs sign-in like any work there; so does a spoken "voice on".
        for gated in ["voice_machine_files", "voice_machine_run"] {
            assert_eq!(
                feature_of(gated, &json!({})),
                Some(Feature::Machines),
                "{gated}"
            );
        }
        assert_eq!(
            feature_of(
                "voice_settings_set",
                &json!({"key": "voice.on", "value": true})
            ),
            Some(Feature::Voice)
        );
        assert_eq!(
            feature_of(
                "voice_settings_set",
                &json!({"key": "voice.sign", "value": "bubble"})
            ),
            None
        );
        assert_eq!(
            feature_of("voice_set", &json!({"values": {"on": false}})),
            None
        );
        assert_eq!(
            feature_of("voice_set", &json!({"values": {"voice": 3}})),
            None
        );
        assert_eq!(
            feature_of("plan_run_start", &json!({})),
            Some(Feature::Plans)
        );
        assert_eq!(
            feature_of("remote_connect", &json!({})),
            Some(Feature::Machines)
        );
        assert_eq!(
            feature_of("relay_pair_start", &json!({})),
            Some(Feature::Machines)
        );
        assert_eq!(
            feature_of("remote_call", &json!({"cmd": "files_read", "args": {}})),
            Some(Feature::Machines)
        );
    }

    /// A window's state text is read on this machine by its own window; reaching another machine's window state
    /// goes through `remote_call` / `feature_elsewhere`, which need sign-in like any other work there.
    #[test]
    fn another_machines_window_state_needs_sign_in() {
        for c in ["window_state", "window_state_watch", "window_state_answer"] {
            let wrapped = json!({"cmd": c, "args": {}});
            assert_eq!(
                feature_of("remote_call", &wrapped),
                Some(Feature::Machines),
                "{c}"
            );
            assert_eq!(feature_elsewhere(c, &json!({})), Some(Feature::Machines));
        }
    }

    #[test]
    fn stopping_what_runs_is_never_refused_even_on_another_machine() {
        for c in ["agent_stop", "plan_run_stop", "term_kill", "agent_respond"] {
            assert_eq!(feature_of(c, &json!({})), None);
            assert_eq!(feature_elsewhere(c, &json!({})), None);
        }
        // Through a path of two masters.
        let nested = json!({"cmd": "remote_call", "args": {"cmd": "agent_stop", "args": {}}});
        assert_eq!(feature_of("remote_call", &nested), None);
        assert_eq!(
            feature_elsewhere("files_read", &json!({})),
            Some(Feature::Machines)
        );
    }

    #[test]
    fn the_voices_machine_and_settings_commands_are_the_own_windows_only() {
        for c in [
            "voice_machines",
            "voice_machine_files",
            "voice_machine_run",
            "voice_help",
            "voice_settings_get",
            "voice_settings_check",
            "voice_settings_set",
        ] {
            assert!(own_window_only(c), "{c}");
        }
        for c in [
            "voice_status",
            "voice_set",
            "settings_set",
            "voice_self_brief",
        ] {
            assert!(!own_window_only(c), "{c}");
        }
        assert!(!is_refusal(OWN_WINDOW_ONLY));
    }

    #[test]
    fn a_refusal_names_the_feature_and_is_known_as_one() {
        let r = refusal(Feature::Agent);
        assert!(is_refusal(&r));
        assert!(r.starts_with("Needs sign-in (agent):"));
        assert!(!is_refusal("Not signed in."));
    }
}
