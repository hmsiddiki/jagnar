//! `jagnar-master`: Jagnar without a window, for a Linux server or VPS (Milestone 16). The desktop app reaches it over
//! SSH; see master.rs.
//!
//! jagnar-master serve       run the background service (also as a systemd user service): a small watcher that
//!                           starts the core, restarts it after a crash and (This PC) shows the tray icon
//! jagnar-master core        the core itself (started by the watcher)
//! jagnar-master --stdio     what the desktop app starts through SSH (starts the service when needed)
//! jagnar-master start       start the service unless it runs (what the start at boot calls)
//! jagnar-master status      is the service running?
//! jagnar-master stop        stop the service
//! jagnar-master login       sign this machine in to its Jagnar account with an application password
//!                           (--site <address>; --password-stdin reads the login name and password from stdin)
//! jagnar-master logout      forget this machine's sign-in
//! jagnar-master servers     the servers this machine connects to: list, add <ssh address>, remove <name>
//! jagnar-master pair        pair with a computer through the relay (--code <pairing code>; --relay <address> only for your own relay)
//! jagnar-master projects    the projects this master works on: list, add <folder>, remove <name>
//! jagnar-master inbox       questions and notes: list, show <number>, answer <number> <choice> [text]
//! jagnar-master update      put a newer version in (the running service does it and restarts from it)
//! jagnar-master version     this program's version
//! jagnar-master service     start this master when its machine starts, with nobody signed in: on, off, status (T4)
//! jagnar-master plan        plan runs: run <plan file> (follows it; Ctrl+C leaves, the run goes on), follow, list, stop
//! Options: --data <folder>  where its database and settings are (default: the desktop app's data when the app is on
//!                           this computer, else ~/.local/share/jagnar)

use std::path::PathBuf;

#[cfg(feature = "desktop")]
#[path = "../master_tray.rs"]
mod master_tray;

/// This PC's master shows a tray icon where there is a desktop to show it on (migration M4c; the watcher's, M5b).
fn tray() -> Option<jagnar_lib::master::Tray> {
    #[cfg(feature = "desktop")]
    if master_tray::can_show() {
        return Some(master_tray::run);
    }
    None
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    // Jagnar's own tools for agents (the same as the desktop app's).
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
    if args.get(1).map(String::as_str) == Some("--mcp-browser") {
        jagnar_lib::run_mcp_browser(
            args.get(2).map(String::as_str).unwrap_or("."),
            args.get(3).map(String::as_str),
        );
        return;
    }
    let data_at = args.iter().position(|a| a == "--data");
    let site_at = args.iter().position(|a| a == "--site");
    let site = site_at.and_then(|i| args.get(i + 1)).map(String::as_str);
    let data = data_at
        .and_then(|i| args.get(i + 1))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("JAGNAR_MASTER_DATA").map(PathBuf::from))
        .unwrap_or_else(jagnar_lib::master::default_data_dir);
    jagnar_lib::master::use_data_dir(&data);
    let command = args
        .iter()
        .enumerate()
        .skip(1)
        .find(|(i, a)| {
            !a.starts_with("--")
                && Some(*i) != data_at.map(|d| d + 1)
                && Some(*i) != site_at.map(|d| d + 1)
        })
        .map(|(_, a)| a.as_str());
    // M8a: a terminal command starts with "Update available: x" when its running master found one (status says it
    // in its own lines; the service, its core and the window's bridge never print it).
    if matches!(
        command,
        Some(
            "login"
                | "logout"
                | "servers"
                | "pair"
                | "projects"
                | "inbox"
                | "plan"
                | "task"
                | "tasks"
                | "skill"
        )
    ) && !args.iter().any(|a| a == "--stdio")
    {
        jagnar_lib::master::update_notice(&data);
    }
    let result = if args.iter().any(|a| a == "--stdio") {
        jagnar_lib::master::stdio_bridge(&data, args.iter().any(|a| a == "--window"))
    } else {
        match command {
            Some("serve") => {
                // A restart (Settings, Backups): the service before must end first (it has the data open).
                if let Some(pid) = jagnar_lib::data_location::after_pid(args.iter().cloned()) {
                    jagnar_lib::data_location::wait_for_exit(
                        pid,
                        std::time::Duration::from_secs(30),
                    );
                }
                jagnar_lib::master::serve(&data, tray())
            }
            Some("core") => jagnar_lib::master::serve_core(&data),
            Some("start") => jagnar_lib::master::service::start_cli(&data),
            Some("stop") => {
                let stopped = jagnar_lib::master::stop_service(&data);
                println!("{}", if stopped { "Stopped." } else { "Not running." });
                Ok(())
            }
            Some("status") => jagnar_lib::master::status_cli(&data),
            Some("see") => jagnar_lib::master::see_cli(
                &data,
                &args.iter().skip_while(|a| a.as_str() != "see").skip(1).cloned().collect::<Vec<_>>(),
            ),
            // The screen helper from a terminal (checks; the sign-in starts `jagnar --screen-helper`, which opens
            // no console).
            Some("screen-helper") => {
                jagnar_lib::screen_helper::run(&data);
                Ok(())
            }
            Some("screen-admin") => jagnar_lib::master::service::screen_admin_cli(
                &data,
                &args.iter().skip_while(|a| a.as_str() != "screen-admin").skip(1).cloned().collect::<Vec<_>>(),
            ),
            Some("update") => jagnar_lib::master::update_cli(&data),
            Some("version") => {
                println!("{}", env!("CARGO_PKG_VERSION"));
                Ok(())
            }
            Some("login") => jagnar_lib::account::cli_login(
                &jagnar_lib::master::accounts_at(&data),
                site,
                args.iter().any(|a| a == "--password-stdin"),
            )
            .inspect(|_| {
                jagnar_lib::master::report_device_at(&data);
                // O1-M: synced memory is turned on from a window (Memory, Memory disk), on this machine's page.
                println!(
                    "To keep About me and Tools and models the same on all your devices, open this machine in a Jagnar window: Memory, Memory disk, Your Jagnar account."
                );
            }),
            Some("logout") => {
                jagnar_lib::account::cli_logout(&jagnar_lib::master::accounts_at(&data), site)
            }
            Some(c @ ("servers" | "pair" | "projects" | "inbox" | "plan" | "task" | "tasks" | "skill" | "service" | "guard" | "on")) => {
                let rest: Vec<String> = args
                    .iter()
                    .skip_while(|a| a.as_str() != c)
                    .skip(1)
                    .cloned()
                    .collect();
                match c {
                    "servers" => jagnar_lib::master::servers_cli(&data, &rest),
                    "projects" => jagnar_lib::master::projects_cli(&data, &rest),
                    "inbox" => jagnar_lib::master::inbox_cli(&data, &rest),
                    "plan" => jagnar_lib::master::plan_cli(&data, &rest),
                    "task" | "tasks" => jagnar_lib::master::tasks_cli(&data, &rest),
                    "skill" => jagnar_lib::master::skills_cli(&data, &rest),
                    "service" => jagnar_lib::master::service::service_cli(&data, &rest),
                    "guard" => jagnar_lib::master::guard_cli(&data, &rest),
                    "on" => jagnar_lib::master::on_cli(&data, &rest),
                    _ => jagnar_lib::master::pair_cli(&data, &rest),
                }
            }
            _ => {
                eprintln!(
                    "Usage: jagnar-master serve | core | --stdio | start | status | see | screen-admin | stop | service | update | version | login | logout | servers | pair | projects | inbox | plan | task | skill | guard | on  [--data <folder>] [--site <address>]"
                );
                std::process::exit(2);
            }
        }
    };
    if let Err(e) = result {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
