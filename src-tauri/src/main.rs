// Keeps a console window from opening next to the app on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `jagnar --mcp <folder>`: answer an agent's code-index tools on stdin/stdout, with no window.
    let args: Vec<String> = std::env::args().collect();
    // `--agent ...`: Jagnar's own agent in the current folder, speaking JSON lines on stdin/stdout.
    if args.get(1).map(String::as_str) == Some("--agent") {
        std::process::exit(jagnar_lib::run_agent(&args[2..]));
    }
    if args.get(1).map(String::as_str) == Some("--mcp") {
        jagnar_lib::run_mcp(
            args.get(2).map(String::as_str).unwrap_or("."),
            jagnar_lib::mcp_memory_args(&args),
            jagnar_lib::mcp_session_arg(&args),
        );
        return;
    }
    // `jagnar --mcp-run <folder> --db <database> --run <id> --step <id>`: runner v2's tools for a step session.
    if args.get(1).map(String::as_str) == Some("--mcp-run") {
        jagnar_lib::run_mcp_run(&args);
        return;
    }
    // `jagnar --mcp-browser <folder> [state file]`: the test browser's tools for an agent.
    if args.get(1).map(String::as_str) == Some("--mcp-browser") {
        jagnar_lib::run_mcp_browser(
            args.get(2).map(String::as_str).unwrap_or("."),
            args.get(3).map(String::as_str),
        );
        return;
    }
    // `jagnar --screen-helper --data <folder>`: the voice's eyes and hands in the signed-in session for a master
    // started at boot (Stage V, screen_helper.rs); no window.
    if args.get(1).map(String::as_str) == Some("--screen-helper") {
        let data = args
            .iter()
            .position(|a| a == "--data")
            .and_then(|i| args.get(i + 1))
            .map(std::path::PathBuf::from)
            .unwrap_or_else(jagnar_lib::master::default_data_dir);
        jagnar_lib::screen_helper::run(&data);
        return;
    }
    jagnar_lib::run()
}
