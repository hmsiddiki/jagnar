//! Model servers that run on this computer (Ollama, OmniRoute): whether one is installed when its address does not
//! answer, and starting it for the user.

use crate::llm::{Endpoint, Kind};
use serde::Serialize;
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// What Jagnar found about a provider's server on this computer.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct LocalServer {
    /// "ollama" or "omniroute".
    pub program: String,
    pub installed: bool,
    /// Where it is installed (empty when not).
    pub path: String,
    /// The command Jagnar runs to start it (shown to the user).
    pub start: String,
}

/// The program behind a provider, when Jagnar knows how to find and start it.
pub fn program_for(ep: &Endpoint) -> Option<&'static str> {
    if !ep.is_local() {
        return None;
    }
    if ep.kind == Kind::Ollama {
        Some("ollama")
    } else if ep.id == "omniroute" || ep.url.contains(":20128") {
        Some("omniroute")
    } else {
        None
    }
}

/// The port in an address such as http://localhost:20128/v1.
pub fn port_of(url: &str) -> Option<u16> {
    let rest = url.split("://").nth(1).unwrap_or(url);
    let host = rest.split('/').next()?;
    host.rsplit_once(':')?.1.parse().ok()
}

/// Places installers put these programs when they are not on PATH (for example a window started from the desktop
/// with an older PATH).
fn usual_places(program: &str) -> Vec<PathBuf> {
    let env = |k: &str| std::env::var_os(k).map(PathBuf::from);
    let mut list = Vec::new();
    if cfg!(windows) {
        if let Some(local) = env("LOCALAPPDATA") {
            list.push(local.join("Programs").join("Ollama").join("ollama.exe"));
        }
        // O2-E: Node.js unpacked for this user; npm puts global programs (omniroute) next to it.
        if let Some(local) = env("LOCALAPPDATA") {
            let node = local.join("Programs").join("nodejs");
            list.push(node.join(format!("{program}.exe")));
            list.push(node.join(format!("{program}.cmd")));
        }
        if let Some(roaming) = env("APPDATA") {
            list.push(roaming.join("npm").join(format!("{program}.cmd")));
        }
        // Node.js's installer (a new install is not on the PATH Jagnar started with).
        if let Some(files) = env("ProgramFiles") {
            let node = files.join("nodejs");
            list.push(node.join(format!("{program}.exe")));
            list.push(node.join(format!("{program}.cmd")));
        }
    } else {
        for dir in ["/usr/local/bin", "/opt/homebrew/bin", "/usr/bin"] {
            list.push(PathBuf::from(dir).join(program));
        }
        if let Some(home) = env("HOME") {
            list.push(home.join(".npm-global").join("bin").join(program));
            list.push(home.join(".local").join("bin").join(program));
            // O2-E: Node.js unpacked for this user, with npm's global programs.
            list.push(home.join(".local").join("node").join("bin").join(program));
        }
    }
    list.into_iter()
        .filter(|p| p.file_stem().is_some_and(|s| s == program))
        .collect()
}

/// O2-E: a program found in a Node.js unpacked for this user (npm, omniroute) starts with `env node`; that folder is
/// not on the PATH Jagnar started with, so the program's own folder goes first for it.
pub(crate) fn own_dir_first(cmd: &mut Command, path: &std::path::Path) {
    let Some(dir) = path.parent() else { return };
    let now = std::env::var_os("PATH").unwrap_or_default();
    let mut dirs = vec![dir.to_path_buf()];
    dirs.extend(std::env::split_paths(&now));
    if let Ok(p) = std::env::join_paths(dirs) {
        cmd.env("PATH", p);
    }
}

pub(crate) fn find(program: &str) -> Option<PathBuf> {
    crate::terminal::find_on_path(program)
        .or_else(|| usual_places(program).into_iter().find(|p| p.is_file()))
}

fn start_args(program: &str, ep: &Endpoint) -> Vec<String> {
    match program {
        "ollama" => vec!["serve".into()],
        _ => {
            // Not --daemon: that starts the server in a console window of its own. Jagnar starts it hidden and does
            // not wait for it; it keeps running when Jagnar closes.
            let mut a: Vec<String> = ["serve", "--no-open", "--no-tray"]
                .map(String::from)
                .to_vec();
            if let Some(port) = port_of(&ep.url) {
                a.extend(["--port".into(), port.to_string()]);
            }
            a
        }
    }
}

/// Splits a start command into words; "double quotes" keep spaces (paths such as "C:\My models\a.gguf").
pub fn words(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut any = false;
    for c in command.chars() {
        match c {
            '"' => {
                quoted = !quoted;
                any = true;
            }
            c if c.is_whitespace() && !quoted => {
                if any {
                    out.push(std::mem::take(&mut cur));
                    any = false;
                }
            }
            c => {
                cur.push(c);
                any = true;
            }
        }
    }
    if any {
        out.push(cur);
    }
    out
}

/// The user's own start command for a server on this computer (llama.cpp, LM Studio, vLLM…), as words. Only for
/// local addresses; Ollama and OmniRoute use Jagnar's own commands.
fn custom_command(ep: &Endpoint, custom: Option<&str>) -> Option<Vec<String>> {
    if !ep.is_local() || program_for(ep).is_some() {
        return None;
    }
    Some(words(custom?.trim())).filter(|w| !w.is_empty())
}

/// A program named in a start command: a path, or a name found on PATH.
fn resolve(program: &str) -> Option<PathBuf> {
    let p = PathBuf::from(program);
    if p.components().count() > 1 {
        return p.is_file().then_some(p);
    }
    crate::terminal::find_on_path(program)
}

/// Whether the provider's program is installed here: Ollama and OmniRoute, or a server with the user's start command.
pub fn status(ep: &Endpoint, custom: Option<&str>) -> Option<LocalServer> {
    if let Some(w) = custom_command(ep, custom) {
        let path = resolve(&w[0]);
        return Some(LocalServer {
            program: w[0].clone(),
            installed: path.is_some(),
            path: path
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
            start: custom.unwrap_or("").trim().to_string(),
        });
    }
    let program = program_for(ep)?;
    let path = find(program);
    Some(LocalServer {
        program: program.into(),
        installed: path.is_some(),
        path: path
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or_default(),
        start: format!("{program} {}", start_args(program, ep).join(" ")),
    })
}

/// Starts the provider's server in the background and waits until its address answers (at most a minute).
pub fn start(ep: &Endpoint, custom: Option<&str>) -> Result<(), String> {
    let (program, path, args) = if let Some(w) = custom_command(ep, custom) {
        let path =
            resolve(&w[0]).ok_or_else(|| format!("{} was not found on this computer.", w[0]))?;
        (w[0].clone(), path, w[1..].to_vec())
    } else {
        let program = program_for(ep).ok_or("Jagnar does not know how to start this provider.")?;
        let path =
            find(program).ok_or_else(|| format!("{program} is not installed on this computer."))?;
        (program.to_string(), path, start_args(program, ep))
    };
    // The server itself (models load later, each checked then): Ollama ~0.3 GB, OmniRoute ~0.6 GB, others ~1 GB.
    let need = match program.as_str() {
        "ollama" => 0.3,
        "omniroute" => 0.6,
        _ => 1.0,
    };
    crate::machine::check(&program, need)?;
    let mut cmd = Command::new(&path);
    own_dir_first(&mut cmd, &path);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        // A hidden console: the script and the server it starts inherit it, so no window opens.
        cmd.creation_flags(0x0800_0000);
    }
    // The server keeps running when Jagnar closes, like when the user starts it themselves.
    cmd.spawn()
        .map_err(|e| format!("{program} could not start: {e}"))?;
    let until = Instant::now() + Duration::from_secs(60);
    while Instant::now() < until {
        if answers(ep) {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(700));
    }
    Err(format!(
        "{program} was started but {} did not answer within a minute. Its own window or log may say why.",
        ep.url
    ))
}

/// The server at the endpoint answers: any answer counts, a refused key included (the window then asks for the key).
pub fn answers(ep: &Endpoint) -> bool {
    match crate::llm::list_models(ep, false) {
        Ok(_) => true,
        Err(e) => !e.contains("could not be reached"),
    }
}

/// The key in OmniRoute's answer to "create an API key" (top level or under data), if there is one.
fn key_in(answer: &str) -> Option<String> {
    let v: serde_json::Value = serde_json::from_str(answer.get(answer.find('{')?..)?).ok()?;
    [
        &v["key"],
        &v["data"]["key"],
        &v["apiKey"],
        &v["data"]["apiKey"],
    ]
    .into_iter()
    .find_map(|k| k.as_str().filter(|s| s.len() >= 8).map(str::to_string))
}

/// The models in OmniRoute's own list that it marks available (from providers that are connected and working), as
/// "provider/model". OmniRoute's OpenAI-style list also names models of providers that are not connected.
/// None when it cannot be asked (then nothing is left out).
pub fn omniroute_available(ep: &Endpoint) -> Option<std::collections::HashSet<String>> {
    let path = find("omniroute")?;
    let mut cmd = Command::new(&path);
    own_dir_first(&mut cmd, &path);
    cmd.args(["api", "models", "get-api-models", "--output", "json"])
        .stdin(Stdio::null());
    if let Some(port) = port_of(&ep.url) {
        cmd.env("OMNIROUTE_BASE_URL", format!("http://localhost:{port}"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output().ok()?;
    available_in(&String::from_utf8_lossy(&out.stdout))
}

fn available_in(answer: &str) -> Option<std::collections::HashSet<String>> {
    let start = answer.lines().position(|l| l.starts_with('{'))?;
    let json: String = answer.lines().skip(start).collect::<Vec<_>>().join("\n");
    let v: serde_json::Value = serde_json::from_str(&json).ok()?;
    let list = v["models"].as_array()?;
    Some(
        list.iter()
            .filter(|m| m["available"].as_bool() != Some(false))
            .filter_map(|m| m["fullModel"].as_str().map(str::to_string))
            .collect(),
    )
}

/// Asks the OmniRoute running on this computer for a new API key named "Jagnar", through its own command line (it
/// signs in with this machine's local token). The key goes back to the caller only, to be kept in the credential
/// store; it is never shown.
pub fn omniroute_new_key(ep: &Endpoint) -> Result<String, String> {
    if program_for(ep) != Some("omniroute") {
        return Err("This is not an OmniRoute on this computer.".into());
    }
    let path = find("omniroute").ok_or("OmniRoute is not installed on this computer.")?;
    // The request body goes through a file: quotes in arguments do not survive the .cmd wrapper on Windows.
    let body =
        std::env::temp_dir().join(format!("jagnar-omniroute-{}.json", crate::llm::short_id()));
    std::fs::write(&body, r#"{"name":"Jagnar"}"#).map_err(|e| e.to_string())?;
    let mut cmd = Command::new(&path);
    own_dir_first(&mut cmd, &path);
    cmd.args([
        "api",
        "api-keys",
        "post-api-keys",
        "--output",
        "json",
        "--body",
    ])
    .arg(format!("@{}", body.display()))
    .stdin(Stdio::null());
    if let Some(port) = port_of(&ep.url) {
        cmd.env("OMNIROUTE_BASE_URL", format!("http://localhost:{port}"));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let out = cmd.output();
    let _ = std::fs::remove_file(&body);
    let out = out.map_err(|e| format!("OmniRoute could not be asked: {e}"))?;
    let text = String::from_utf8_lossy(&out.stdout).into_owned();
    key_in(&text).ok_or_else(|| {
        // Never echo the answer itself: it could hold a key. Its first line of errors is enough.
        let err = String::from_utf8_lossy(&out.stderr);
        let why = err
            .lines()
            .map(str::trim)
            .find(|l| l.to_lowercase().contains("error") || l.contains("HTTP"))
            .unwrap_or("no key in its answer");
        format!("OmniRoute did not make a key ({why}). Make one in its dashboard under Endpoints instead.")
    })
}

/// What the setup wizard needs to know about this computer's tools.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tools {
    pub ollama: bool,
    pub node: bool,
    pub npm: bool,
    pub omniroute: bool,
    /// Windows' package manager (installs with Windows' own admin prompt).
    pub winget: bool,
    pub os: String,
}

pub fn tools() -> Tools {
    let on = |p: &str| find(p).is_some() || crate::terminal::find_on_path(p).is_some();
    Tools {
        ollama: on("ollama"),
        node: on("node"),
        npm: on("npm"),
        omniroute: on("omniroute"),
        winget: cfg!(windows) && crate::terminal::find_on_path("winget").is_some(),
        os: std::env::consts::OS.into(),
    }
}

/// How a tool the setup wizard needs is installed on this machine (24z3 D2): the command the user reads before saying
/// yes, then watches running in a terminal on this machine (a password prompt answered there). Windows uses winget,
/// Ollama for the user only (no admin prompt); Node.js needs Windows' own permission on this machine's screen.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct InstallPlan {
    pub tool: String,
    /// The command as the user reads it.
    pub line: String,
    /// Windows asks for permission on this machine's own screen (UAC): someone there clicks Yes.
    pub admin: bool,
    /// What runs (the program found on this machine and its arguments).
    #[serde(skip)]
    pub program: String,
    #[serde(skip)]
    pub args: Vec<String>,
}

/// Where to get a tool by hand when there is no command for it here (an error starting with "link:").
fn link(tool: &str) -> String {
    let url = match tool {
        "ollama" => "https://ollama.com/download",
        "claude" => "https://code.claude.com/docs/en/setup",
        _ => "https://nodejs.org",
    };
    format!("link:{url}")
}

fn found(program: &str) -> Option<String> {
    if program == "claude" {
        // Off PATH too, where its installer puts it (z8), so a sign-in right after the install finds it.
        return crate::agent::find_claude().map(|p| p.to_string_lossy().to_string());
    }
    find(program).map(|p| p.to_string_lossy().to_string())
}

/// c1: Claude Code on this machine, as the window shows it.
#[derive(Debug, Clone, Serialize, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct ClaudeStatus {
    pub installed: bool,
    pub version: String,
    /// From `claude auth status`; None when it could not tell.
    pub signed_in: Option<bool>,
    /// How it is signed in, in its own words (for example "Claude Max account").
    pub method: String,
}

pub fn claude_status() -> ClaudeStatus {
    let info = crate::agent::info();
    let Some(claude) = crate::agent::find_claude().filter(|_| info.available) else {
        return ClaudeStatus {
            installed: false,
            version: String::new(),
            signed_in: None,
            method: String::new(),
        };
    };
    // Its answer within 15 seconds, else not known.
    let ask = |what: &str| {
        let mut c = std::process::Command::new(&claude);
        c.args(["auth", "status", what])
            .stdin(std::process::Stdio::null());
        crate::agent::no_window(&mut c);
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let _ = tx.send(c.output());
        });
        let out = rx
            .recv_timeout(std::time::Duration::from_secs(15))
            .ok()?
            .ok()?;
        Some(String::from_utf8_lossy(&out.stdout).into_owned())
    };
    let signed_in = ask("--json").and_then(|out| signed_in_from(&out));
    let method = if signed_in == Some(true) {
        ask("--text").map(|t| method_from(&t)).unwrap_or_default()
    } else {
        String::new()
    };
    ClaudeStatus {
        installed: true,
        version: info.version.trim_end_matches(" (Claude Code)").to_string(),
        signed_in,
        method,
    }
}

/// `claude auth status --json`'s "loggedIn".
fn signed_in_from(out: &str) -> Option<bool> {
    let start = out.find('{')?;
    let v: serde_json::Value = serde_json::from_str(out[start..].trim()).ok()?;
    v["loggedIn"].as_bool()
}

/// The "Login method: …" line of `claude auth status --text` (never the e-mail or organisation lines).
fn method_from(text: &str) -> String {
    text.lines()
        .find_map(|l| l.trim().strip_prefix("Login method:"))
        .map(|m| m.trim().to_string())
        .unwrap_or_default()
}

/// The install of `tool` on this machine, or why there is none: "link:<url>" to get it by hand, or a sentence.
pub fn install_plan(tool: &str) -> Result<InstallPlan, String> {
    plan_for(tool, std::env::consts::OS, &found)
}

/// Starts the install in a terminal on this machine (the user said yes to the plan's line); the terminal's id.
/// Its output and the exit code reach `channel`; typing goes in through the terminal's write.
pub fn install_start(
    terminals: &crate::terminal::Terminals,
    tool: &str,
    cols: u16,
    rows: u16,
    channel: crate::sink::Sink<crate::terminal::TermEvent>,
) -> Result<String, String> {
    let plan = install_plan(tool).map_err(|e| match e.strip_prefix("link:") {
        Some(url) => format!("There is no install command for {tool} here; get it from {url}."),
        None => e,
    })?;
    // Room first: the installers themselves need some memory and the download needs disk.
    crate::machine::check(tool, 0.5)?;
    let cwd = crate::agent_config::home_dir().unwrap_or_else(std::env::temp_dir);
    terminals.spawn_program(
        "setup",
        &cwd,
        &plan.program,
        &plan.args,
        cols,
        rows,
        channel,
    )
}

/// O2-E (Windows Sandbox): a script given to powershell.exe as one argument lost its double quotes on the way (the
/// command line's own quoting), so it did not run; as -EncodedCommand (base64 of UTF-16LE) nothing is lost.
pub(crate) fn encoded(script: &str) -> String {
    use base64::Engine;
    let bytes: Vec<u8> = script.encode_utf16().flat_map(u16::to_le_bytes).collect();
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// O2-E: what the user reads before Node.js is installed on Windows (the script below does it).
const NODE_WINDOWS_LINE: &str = "Node.js 24 LTS from nodejs.org into %LOCALAPPDATA%\\Programs\\nodejs, on your PATH (no admin rights needed)";
/// The newest Node.js 24 LTS from nodejs.org's own list, its zip unpacked for this user, the user's PATH told. O2-E
/// (Windows Sandbox): on Node.js 26 OmniRoute's native modules (better-sqlite3, keytar) had no ready builds and npm
/// tried to compile them, which a clean machine cannot; 24 is in OmniRoute's supported range and has them.
const NODE_WINDOWS: &str = r#"$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'
$a = if ($env:PROCESSOR_ARCHITECTURE -eq 'ARM64') { 'arm64' } else { 'x64' }
$all = Invoke-RestMethod https://nodejs.org/dist/index.json
$v = ($all | Where-Object { $_.lts -and $_.version -like 'v24.*' } | Select-Object -First 1).version
Write-Host "Node.js $v ($a) from nodejs.org"
$base = Join-Path $env:LOCALAPPDATA 'Programs'; New-Item -ItemType Directory -Force $base | Out-Null
$zip = Join-Path $env:TEMP "node-$v-win-$a.zip"
Invoke-WebRequest "https://nodejs.org/dist/$v/node-$v-win-$a.zip" -OutFile $zip -UseBasicParsing
$d = Join-Path $base 'nodejs'
if (Test-Path $d) { Write-Host "$d is there already; it is left as it is."; exit 1 }
Expand-Archive $zip $base -Force; Rename-Item (Join-Path $base "node-$v-win-$a") 'nodejs'; Remove-Item $zip
$p = [Environment]::GetEnvironmentVariable('Path', 'User')
if (-not ($p -split ';' | Where-Object { $_ -eq $d })) { [Environment]::SetEnvironmentVariable('Path', "$d;$p", 'User') }
& (Join-Path $d 'node.exe') --version"#;

/// O2-E: what the user reads before Node.js is installed on Linux or macOS.
const NODE_UNIX_LINE: &str = "Node.js 24 LTS from nodejs.org into ~/.local/node, on your PATH from ~/.profile (no sudo needed)";
/// The newest Node.js 24 LTS from nodejs.org's list (its tab file: column 10 is the LTS name or "-"), unpacked for
/// this user (24 as on Windows: OmniRoute's native modules have ready builds for it).
const NODE_UNIX: &str = r#"set -e
case "$(uname -s)" in Linux) o=linux ;; Darwin) o=darwin ;; *) echo "No Node.js build for $(uname -s)"; exit 1 ;; esac
case "$(uname -m)" in x86_64|amd64) a=x64 ;; aarch64|arm64) a=arm64 ;; *) echo "No Node.js build for $(uname -m)"; exit 1 ;; esac
v=$(curl -fsSL https://nodejs.org/dist/index.tab | awk -F'\t' 'NR>1 && $10!="-" && $1 ~ /^v24\./ {print $1; exit}')
echo "Node.js $v ($o-$a) from nodejs.org"
d="$HOME/.local/node"
if [ -e "$d" ]; then echo "$d is there already; it is left as it is."; exit 1; fi
t=$(mktemp -d)
curl -fsSL "https://nodejs.org/dist/$v/node-$v-$o-$a.tar.gz" | tar -xz -C "$t"
mkdir -p "$HOME/.local"; mv "$t/node-$v-$o-$a" "$d"; rmdir "$t"
for f in "$HOME/.profile" "$HOME/.zprofile"; do
  if [ "$f" = "$HOME/.profile" ] || [ "$o" = darwin ]; then
    grep -qs '.local/node/bin' "$f" || printf '\nexport PATH="$HOME/.local/node/bin:$PATH"\n' >> "$f"
  fi
done
"$d/bin/node" --version"#;

/// O2-E: what the user reads before Ollama is installed on a Windows without winget.
const OLLAMA_WINDOWS_LINE: &str =
    "Ollama's own installer from ollama.com, quietly, for you only (no admin rights needed)";
const OLLAMA_WINDOWS: &str = r#"$ErrorActionPreference = 'Stop'; $ProgressPreference = 'SilentlyContinue'
$f = Join-Path $env:TEMP 'OllamaSetup.exe'
Write-Host 'Ollama from ollama.com'
Invoke-WebRequest https://ollama.com/download/OllamaSetup.exe -OutFile $f -UseBasicParsing
$p = Start-Process $f -ArgumentList '/VERYSILENT', '/SUPPRESSMSGBOXES', '/NORESTART' -PassThru
$p.WaitForExit()
Remove-Item $f
if ($p.ExitCode -ne 0) { Write-Host "The installer ended with $($p.ExitCode)."; exit $p.ExitCode }
& (Join-Path $env:LOCALAPPDATA 'Programs\Ollama\ollama.exe') --version"#;

fn plan_for(
    tool: &str,
    os: &str,
    found: &dyn Fn(&str) -> Option<String>,
) -> Result<InstallPlan, String> {
    let plan = |line: &str, program: String, args: Vec<String>, admin: bool| InstallPlan {
        tool: tool.into(),
        line: line.into(),
        admin,
        program,
        args,
    };
    let words = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
    if !matches!(
        tool,
        "ollama" | "node" | "omniroute" | "claude" | "claude-sign-in"
    ) {
        return Err("Jagnar does not install that.".into());
    }
    // c1: Claude Code's own native installer (for the user, no admin prompt), and its sign-in in the same terminal.
    if tool == "claude-sign-in" {
        let claude = found("claude").ok_or("Claude Code is not installed here yet.")?;
        return Ok(plan(
            "claude auth login",
            claude,
            words("auth login"),
            false,
        ));
    }
    if tool == "claude" {
        if os == "windows" {
            let line = "irm https://claude.ai/install.ps1 | iex";
            let mut args = words("-NoProfile -ExecutionPolicy Bypass -Command");
            args.push(line.into());
            return Ok(plan(line, "powershell.exe".into(), args, false));
        }
        found("curl").ok_or_else(|| link(tool))?;
        found("bash").ok_or_else(|| link(tool))?;
        let line = "curl -fsSL https://claude.ai/install.sh | bash";
        return Ok(plan(
            line,
            "/bin/sh".into(),
            vec!["-c".into(), line.into()],
            false,
        ));
    }
    if tool == "omniroute" {
        let npm = found("npm").ok_or("OmniRoute needs Node.js first (npm was not found).")?;
        let line = "npm install -g omniroute";
        return Ok(if os == "windows" {
            // O2-E (Windows Sandbox): OmniRoute's native modules build with `node` by name, and a Node.js installed a
            // moment ago is not on the PATH this master started with ("'node' is not recognized"): npm's folder
            // first. Through PowerShell, encoded, so no quoting is lost (npm is a .cmd file; ' doubled for PowerShell).
            let dir = std::path::Path::new(&npm)
                .parent()
                .map(|d| d.to_string_lossy().replace('\'', "''"))
                .unwrap_or_default();
            let script = format!(
                "$env:Path = '{dir};' + $env:Path\n& '{}' install -g omniroute\nexit $LASTEXITCODE",
                npm.replace('\'', "''")
            );
            plan(
                line,
                "powershell.exe".into(),
                vec![
                    "-NoProfile".into(),
                    "-ExecutionPolicy".into(),
                    "Bypass".into(),
                    "-EncodedCommand".into(),
                    encoded(&script),
                ],
                false,
            )
        } else {
            // O2-E: npm starts with `env node`; a Node.js in the user's folder is not on PATH yet: its folder first.
            let dir = std::path::Path::new(&npm)
                .parent()
                .map(|d| d.to_string_lossy().to_string())
                .unwrap_or_default();
            let script = format!("PATH=\"{dir}:$PATH\" \"{npm}\" install -g omniroute");
            plan(line, "/bin/sh".into(), vec!["-c".into(), script], false)
        });
    }
    // O2-E: Node.js for this user only, from nodejs.org (no admin prompt, no sudo; Windows Sandbox and servers have no
    // winget or package manager Jagnar may use): the newest LTS, unpacked into the user's folder and put on the user's
    // PATH for new programs; Jagnar finds it there at once (usual_places).
    if tool == "node" {
        if os == "windows" {
            return Ok(plan(
                NODE_WINDOWS_LINE,
                "powershell.exe".into(),
                vec![
                    "-NoProfile".into(),
                    "-ExecutionPolicy".into(),
                    "Bypass".into(),
                    "-EncodedCommand".into(),
                    encoded(NODE_WINDOWS),
                ],
                false,
            ));
        }
        found("curl").ok_or_else(|| link(tool))?;
        found("tar").ok_or_else(|| link(tool))?;
        return Ok(plan(
            NODE_UNIX_LINE,
            "/bin/sh".into(),
            vec!["-c".into(), NODE_UNIX.into()],
            false,
        ));
    }
    if os == "windows" {
        // Ollama for this user only: winget when there is one, else Ollama's own installer, quietly.
        let Some(winget) = found("winget") else {
            return Ok(plan(
                OLLAMA_WINDOWS_LINE,
                "powershell.exe".into(),
                vec![
                    "-NoProfile".into(),
                    "-ExecutionPolicy".into(),
                    "Bypass".into(),
                    "-EncodedCommand".into(),
                    encoded(OLLAMA_WINDOWS),
                ],
                false,
            ));
        };
        // The user said yes after reading what it installs: winget's source and package terms are accepted;
        // --silent keeps the installer's own window from waiting on this machine's screen.
        let rest = "install --id Ollama.Ollama -e --scope user --accept-source-agreements --accept-package-agreements --silent";
        return Ok(plan(&format!("winget {rest}"), winget, words(rest), false));
    }
    if os == "macos" {
        let brew = found("brew").ok_or_else(|| link(tool))?;
        return Ok(plan(
            "brew install ollama",
            brew,
            words("install ollama"),
            false,
        ));
    }
    // Linux: Ollama's own script (it asks for the sudo password in the terminal).
    found("curl").ok_or_else(|| link(tool))?;
    let line = "curl -fsSL https://ollama.com/install.sh | sh";
    Ok(plan(
        line,
        "/bin/sh".into(),
        vec!["-c".into(), line.into()],
        false,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installs_claude_code_with_its_own_installer_and_signs_in_in_the_same_terminal() {
        let none = |_: &str| None;
        let all = |p: &str| Some(format!("/usr/bin/{p}"));
        let win = plan_for("claude", "windows", &none).unwrap();
        assert_eq!(win.line, "irm https://claude.ai/install.ps1 | iex");
        assert_eq!(win.program, "powershell.exe");
        assert_eq!(win.args.last().unwrap(), &win.line);
        assert!(!win.admin);
        let linux = plan_for("claude", "linux", &all).unwrap();
        assert_eq!(linux.line, "curl -fsSL https://claude.ai/install.sh | bash");
        assert_eq!(linux.args, vec!["-c".to_string(), linux.line.clone()]);
        assert!(
            plan_for("claude", "linux", &none)
                .unwrap_err()
                .starts_with("link:")
        );
        let sign_in = plan_for("claude-sign-in", "linux", &all).unwrap();
        assert_eq!(
            (sign_in.program.as_str(), sign_in.args.join(" ")),
            ("/usr/bin/claude", "auth login".into())
        );
        assert!(plan_for("claude-sign-in", "linux", &none).is_err());
    }

    #[test]
    fn reads_claude_codes_sign_in_without_its_e_mail() {
        assert_eq!(
            signed_in_from(r#"{"loggedIn": true, "email": "x"}"#),
            Some(true)
        );
        assert_eq!(signed_in_from("note\n{\"loggedIn\": false}"), Some(false));
        assert_eq!(signed_in_from("Not logged in"), None);
        let text =
            "Login method: Claude Max account\nOrganization: Someone\nEmail: someone@example.com";
        assert_eq!(method_from(text), "Claude Max account");
        assert_eq!(method_from("Email: someone@example.com"), "");
    }

    fn ep(id: &str, kind: Kind, url: &str) -> Endpoint {
        Endpoint {
            id: id.into(),
            kind,
            url: url.into(),
            key: None,
            paid: false,
        }
    }

    #[test]
    fn knows_which_local_providers_it_can_start() {
        assert_eq!(
            program_for(&ep("ollama", Kind::Ollama, "http://127.0.0.1:11434")),
            Some("ollama")
        );
        assert_eq!(
            program_for(&ep("omniroute", Kind::Openai, "http://localhost:20128/v1")),
            Some("omniroute")
        );
        assert_eq!(
            program_for(&ep("router", Kind::Openai, "http://localhost:20128/v1")),
            Some("omniroute")
        );
        assert_eq!(
            program_for(&ep("llamacpp", Kind::Openai, "http://127.0.0.1:8080/v1")),
            None
        );
        assert_eq!(
            program_for(&ep(
                "openrouter",
                Kind::Openrouter,
                "https://openrouter.ai/api/v1"
            )),
            None
        );
        assert_eq!(port_of("http://localhost:20130/v1"), Some(20130));
        assert_eq!(port_of("https://openrouter.ai/api/v1"), None);
        let omni = ep("omniroute", Kind::Openai, "http://localhost:20130/v1");
        assert_eq!(
            start_args("omniroute", &omni),
            ["serve", "--no-open", "--no-tray", "--port", "20130"]
        );
    }

    #[test]
    fn keeps_only_what_omniroute_marks_available() {
        let answer = "Loaded env
{
 \"models\": [{\"fullModel\": \"antigravity/claude-sonnet-4-6\", \"available\": true}, {\"fullModel\": \"antigravity/gemini-4-argon-high\", \"available\": false}]
}";
        let set = available_in(answer).unwrap();
        assert!(set.contains("antigravity/claude-sonnet-4-6"));
        assert!(!set.contains("antigravity/gemini-4-argon-high"));
        assert!(available_in("no json").is_none());
    }

    #[test]
    fn runs_the_users_start_command_for_other_local_servers_only() {
        assert_eq!(
            words(r#"llama-server -m "C:\My models\q.gguf" --port 8080"#),
            [
                "llama-server",
                "-m",
                r"C:\My models\q.gguf",
                "--port",
                "8080"
            ]
        );
        let llama = ep("llamacpp", Kind::Openai, "http://127.0.0.1:8080/v1");
        let cmd = Some("llama-server -m q.gguf");
        assert_eq!(custom_command(&llama, cmd).unwrap()[0], "llama-server");
        assert!(custom_command(&llama, Some("  ")).is_none());
        // Not for servers elsewhere, nor for the ones Jagnar starts itself.
        assert!(custom_command(&ep("x", Kind::Openai, "https://example.com/v1"), cmd).is_none());
        assert!(
            custom_command(&ep("ollama", Kind::Ollama, "http://127.0.0.1:11434"), cmd).is_none()
        );
        let s = status(&llama, Some("surely-not-a-program-xyz --port 8080")).unwrap();
        assert!(!s.installed);
        assert!(status(&llama, None).is_none());
    }

    #[test]
    fn reads_the_new_key_from_omniroutes_answer() {
        let key = |s: &str| key_in(s);
        assert_eq!(
            key("noise\n{\"id\":\"1\",\"key\":\"sk-abcdef123\"}").as_deref(),
            Some("sk-abcdef123")
        );
        assert_eq!(
            key("{\"data\":{\"key\":\"sk-abcdef123\"}}").as_deref(),
            Some("sk-abcdef123")
        );
        assert_eq!(key("{\"error\":\"no\"}"), None);
        assert_eq!(key("no json at all"), None);
    }
    fn decoded(b64: &str) -> String {
        use base64::Engine;
        let bytes = base64::engine::general_purpose::STANDARD
            .decode(b64)
            .unwrap();
        let units: Vec<u16> = bytes
            .chunks(2)
            .map(|c| u16::from_le_bytes([c[0], c[1]]))
            .collect();
        String::from_utf16(&units).unwrap()
    }

    fn with(names: &'static [&'static str]) -> impl Fn(&str) -> Option<String> {
        move |p: &str| names.contains(&p).then(|| format!("/found/{p}"))
    }

    #[test]
    fn plans_an_install_for_each_system() {
        // Windows: Ollama for the user only (no permission prompt); O2-E: Node.js for the user only too.
        let w = with(&["winget", "npm"]);
        let o = plan_for("ollama", "windows", &w).unwrap();
        assert!(
            o.line
                .starts_with("winget install --id Ollama.Ollama -e --scope user"),
            "{}",
            o.line
        );
        assert!(!o.admin);
        assert_eq!(o.program, "/found/winget");
        assert_eq!(o.args[0], "install");
        let n = plan_for("node", "windows", &w).unwrap();
        assert!(!n.admin && n.program == "powershell.exe", "{}", n.line);
        assert_eq!(n.args[n.args.len() - 2], "-EncodedCommand");
        assert_eq!(decoded(n.args.last().unwrap()), NODE_WINDOWS);
        // O2-E: no winget either (Windows Sandbox): Node.js the same way.
        assert_eq!(plan_for("node", "windows", &with(&[])).unwrap(), n);
        let r = plan_for("omniroute", "windows", &w).unwrap();
        assert_eq!(r.line, "npm install -g omniroute");
        assert_eq!(r.program, "powershell.exe");
        assert_eq!(
            decoded(r.args.last().unwrap()),
            "$env:Path = '/found;' + $env:Path\n& '/found/npm' install -g omniroute\nexit $LASTEXITCODE"
        );
        // A ' in a user name is doubled for PowerShell.
        let q = |p: &str| (p == "npm").then(|| "C:\\Users\\O'Neil\\nodejs\\npm.cmd".to_string());
        assert!(
            decoded(
                plan_for("omniroute", "windows", &q)
                    .unwrap()
                    .args
                    .last()
                    .unwrap()
            )
            .contains("O''Neil")
        );
        // No winget: Ollama's own installer, quietly, for the user only.
        let ow = plan_for("ollama", "windows", &with(&[])).unwrap();
        assert!(!ow.admin && ow.program == "powershell.exe");
        // Double quotes and all, unchanged (O2-E: as one -Command argument they were lost).
        assert_eq!(decoded(ow.args.last().unwrap()), OLLAMA_WINDOWS);
        // Mac: Homebrew; Linux: Ollama's script through sh (sudo asks in the terminal).
        let m = plan_for("ollama", "macos", &with(&["brew"])).unwrap();
        assert_eq!(
            (m.line.as_str(), m.program.as_str()),
            ("brew install ollama", "/found/brew")
        );
        let l = plan_for("ollama", "linux", &with(&["curl"])).unwrap();
        assert_eq!(l.program, "/bin/sh");
        assert_eq!(
            l.args,
            ["-c", "curl -fsSL https://ollama.com/install.sh | sh"]
        );
        // O2-E: Node.js on Linux and Mac into ~/.local/node from nodejs.org (no sudo); by hand without curl or tar.
        let nl = plan_for("node", "linux", &with(&["curl", "tar"])).unwrap();
        assert_eq!((nl.program.as_str(), nl.admin), ("/bin/sh", false));
        assert!(
            nl.args[1].contains("nodejs.org/dist/index.tab") && nl.args[1].contains(".local/node")
        );
        assert_eq!(
            plan_for("node", "macos", &with(&["curl", "tar"])).unwrap(),
            nl
        );
        assert_eq!(
            plan_for("node", "linux", &with(&["tar"])).unwrap_err(),
            "link:https://nodejs.org"
        );
        // npm from a Node.js in the user's folder: its folder on PATH first (npm starts with env node).
        let u = plan_for("omniroute", "linux", &with(&["npm"])).unwrap();
        assert_eq!(u.program, "/bin/sh");
        assert_eq!(
            u.args[1],
            "PATH=\"/found:$PATH\" \"/found/npm\" install -g omniroute"
        );
        assert_eq!(u.line, "npm install -g omniroute");
        assert!(
            plan_for("omniroute", "linux", &with(&[]))
                .unwrap_err()
                .contains("Node.js first")
        );
        assert_eq!(
            plan_for("rm", "linux", &with(&[])).unwrap_err(),
            "Jagnar does not install that."
        );
    }
}
