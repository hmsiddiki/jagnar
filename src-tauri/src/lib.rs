//! Jagnar core: projects, files, git, the code index, checks, agent sessions, terminals and the test browser. The
//! desktop app (feature `desktop`, desktop.rs) and the master without a window (master.rs, Milestone 16) both use it.

pub mod account;
pub mod account_list;
pub mod agent;
pub mod agent_config;
pub mod agent_exit;
pub mod agent_tools;
pub mod as_admin;
pub mod attachments;
pub mod backups;
pub mod brain;
pub mod brief;
pub mod browser;
pub mod browser_hands;
pub mod browser_mcp;
pub mod chat_compact;
pub mod chat_handover;
pub mod chat_index;
pub mod chat_limit_wait;
pub mod checks;
pub mod claude_models;
pub mod claude_update;
pub mod compress;
pub mod compress_proxy;
pub mod compress_usage;
pub mod copy_first;
pub mod dap;
pub mod data_location;
pub mod device_keys;
pub mod device_trust;
pub mod direct;
pub mod drafts;
pub mod fcm;
pub mod file_watch;
pub mod files;
pub mod free_relays;
pub mod gate;
pub mod gemini_live;
pub mod git;
pub mod guard;
pub mod home;
pub mod icon_refresh;
pub mod inbox;
pub mod index;
pub mod knowledge;
pub mod knowledge_pack;
pub mod linux_access;
#[cfg(any(target_os = "linux", test))]
pub mod linux_fonts;
pub mod live;
pub mod live_mode;
pub mod live_tools;
pub mod llm;
pub mod local_agent;
pub mod local_servers;
pub mod local_trust;
pub mod login_path;
pub mod lsp;
pub mod mac_permissions;
pub mod machine;
pub mod master;
pub mod master_update;
pub mod mcp;
mod mcp_help;
mod mcp_machines;
mod mcp_settings;
pub mod memory;
pub mod memory_account;
pub mod memory_disk;
pub mod memory_key;
pub mod model_keys;
pub mod model_test;
pub mod notify;
pub mod notify_send;
pub mod omniroute;
pub mod openrouter_auth;
pub mod own_process;
pub mod pair_limits;
pub mod pairing_keys;
pub mod paths;
pub mod pictures;
pub mod pipes;
pub mod places;
pub mod plan;
pub mod plan_data;
pub mod preview;
pub mod project_index;
pub mod projects;
pub mod read_aloud;
pub mod relay;
pub mod relay_client;
pub mod relay_list;
pub mod relay_pick;
pub mod relay_quality;
pub mod relay_server;
pub mod relay_wire;
pub mod remote;
pub mod return_points;
pub mod run_rules;
pub mod runs;
pub mod screen;
pub mod screen_act;
pub mod screen_cmds;
pub mod screen_helper;
pub mod screen_input;
#[cfg(all(target_os = "linux", feature = "desktop"))]
pub mod screen_linux;
pub mod screen_loop;
#[cfg(all(target_os = "macos", feature = "desktop"))]
pub mod screen_mac;
pub mod screen_ocr;
pub mod secrets;
pub mod self_brief;
pub mod servers;
pub mod settings;
pub mod setup_copy;
pub mod sign_in_start;
pub mod sink;
pub mod skill_watch;
pub mod skills;
pub mod snapshots;
pub mod startup;
pub mod static_server;
pub mod step_servers;
pub mod store;
pub mod tasks;
pub mod terminal;
pub mod test_build;
pub mod usage;
pub mod voice;
pub mod voice_find;
pub mod voice_log;
pub mod voice_pc;
pub mod voice_search;
pub mod voice_study;
pub mod voice_thin;
pub mod voice_think;
pub mod web_answer;
pub mod web_find;
pub mod web_outside;
pub mod web_read;
pub mod web_research;
pub mod web_store;
pub mod web_weather;
pub mod window_cover;

#[cfg(feature = "desktop")]
mod clipboard;
#[cfg(feature = "desktop")]
mod desktop;
#[cfg(feature = "desktop")]
mod desktop_notify;
#[cfg(feature = "desktop")]
mod master_notify;
#[cfg(feature = "desktop")]
mod spelling_menu;
#[cfg(feature = "desktop")]
pub use desktop::*;

use std::path::PathBuf;

/// Runs Jagnar's own agent in the current folder (see `local_agent.rs`); returns the exit code.
pub fn run_agent(args: &[String]) -> i32 {
    local_agent::run(args)
}

/// Runs the code-index tools for an agent (see `mcp.rs`).
pub fn run_mcp(folder: &str, memory: Option<(&str, &str)>, session: Option<&str>) {
    let root = std::path::Path::new(folder)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(folder));
    let mut server = mcp::Server::new(&root);
    if let Some((db_file, scope)) = memory
        && let Ok(db) = store::Db::open(std::path::Path::new(db_file))
    {
        server = server.with_memory(db, scope);
        // Step 8 (PLAN-JUDGE-CHAT): the chat's session, for `chat_turns` (the turns of the session it continues from).
        if let Some(id) = session {
            server = server.with_session(id);
        }
        // The memory database sits in the master's data folder: the chat reaches the screen through that master.
        if let Some(dir) = std::path::Path::new(db_file).parent() {
            server = server.with_master(dir);
        }
    }
    // O3: a Claude Code session through Jagnar's compression gets `jagnar_retrieve` (its MCP config sets this).
    if let Some(dir) = std::env::var_os("JAGNAR_RETRIEVE_DIR") {
        server = server.with_retrieve(std::path::Path::new(&dir));
    }
    mcp::serve(&mut server);
}

/// `--mcp <folder> [--memory <database> --scope <project id>]`: the parts after the folder.
pub fn mcp_memory_args(args: &[String]) -> Option<(&str, &str)> {
    let at = |flag: &str| {
        args.iter()
            .position(|a| a == flag)
            .and_then(|i| args.get(i + 1))
            .map(String::as_str)
    };
    Some((at("--memory")?, at("--scope")?))
}

/// `--mcp <folder> ... --session <id>`: the chat session the server was started for.
pub fn mcp_session_arg(args: &[String]) -> Option<&str> {
    args.iter()
        .position(|a| a == "--session")
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

/// `jagnar --mcp-run <folder> --db <database> --run <run id> --step <step id> [--session <id>]`: runner v2's tools
/// for one step session.
pub fn run_mcp_run(args: &[String]) {
    if let Err(e) = plan::v2::tools::serve_from_args(args) {
        eprintln!("{e}");
        std::process::exit(2);
    }
}

/// `jagnar --mcp-browser <folder> [state file]`: the test browser's tools for an agent.
pub fn run_mcp_browser(folder: &str, state: Option<&str>) {
    let root = std::path::Path::new(folder)
        .canonicalize()
        .unwrap_or_else(|_| PathBuf::from(folder));
    browser::tie_to_this_process();
    browser_mcp::serve(&root, state.map(PathBuf::from));
}
