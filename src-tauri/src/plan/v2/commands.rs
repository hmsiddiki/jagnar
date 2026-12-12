//! Shell commands read by code into the shape grants use: a target (path, host, url, service, database, repo,
//! container, process, package, program) and an action (read, run, write, restart, stop, deploy, delete, rewrite,
//! send). docs/RUNNER-V2.md sections 9 and 10b: common commands are matched by code; only a command this parser does
//! not know goes to a model, and it comes back as `unknown`, never guessed.
//!
//! The parser knows quoting, pipes, `&&`/`||`/`;`, redirects, here-documents, `$(…)` and backticks, `sudo`/`env`/
//! `nohup`/`timeout` wrappers, `sh -c`, and runs the command after `ssh host` through itself again with the host set,
//! so `ssh host 'systemctl status php-fpm'` is a read of service php-fpm on host.

use std::fmt;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Action {
    Read,
    /// Runs a program (tests, builds, scripts, package scripts).
    Run,
    Write,
    /// Starts, restarts or reloads a service or container.
    Restart,
    /// Stops a service, container or process.
    Stop,
    /// Sends work to another machine or registry: scp/rsync to a host, git push, publish.
    Deploy,
    Delete,
    /// Force-push and history rewrite.
    Rewrite,
    /// Mail or messages to people.
    Send,
}

impl Action {
    pub fn as_str(self) -> &'static str {
        match self {
            Action::Read => "read",
            Action::Run => "run",
            Action::Write => "write",
            Action::Restart => "restart",
            Action::Stop => "stop",
            Action::Deploy => "deploy",
            Action::Delete => "delete",
            Action::Rewrite => "rewrite",
            Action::Send => "send",
        }
    }

    pub fn parse(s: &str) -> Option<Action> {
        Some(match s.trim().to_lowercase().as_str() {
            "read" | "fetch" | "download" => Action::Read,
            "run" | "execute" => Action::Run,
            "write" | "install" | "create" | "update" | "modify" | "change" => Action::Write,
            "restart" | "reload" | "start" => Action::Restart,
            "stop" | "kill" => Action::Stop,
            "deploy" | "upload" | "push" | "publish" | "release" => Action::Deploy,
            "delete" | "remove" | "uninstall" => Action::Delete,
            "rewrite" | "force-push" => Action::Rewrite,
            "send" => Action::Send,
            _ => return None,
        })
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Kind {
    Path,
    Host,
    Url,
    Service,
    Database,
    Repo,
    Container,
    Process,
    Package,
    Program,
}

impl Kind {
    pub fn as_str(self) -> &'static str {
        match self {
            Kind::Path => "path",
            Kind::Host => "host",
            Kind::Url => "url",
            Kind::Service => "service",
            Kind::Database => "database",
            Kind::Repo => "repo",
            Kind::Container => "container",
            Kind::Process => "process",
            Kind::Package => "package",
            Kind::Program => "program",
        }
    }

    pub fn parse(s: &str) -> Option<Kind> {
        Some(match s.trim().to_lowercase().as_str() {
            "path" | "folder" | "file" | "dir" => Kind::Path,
            "host" | "server" => Kind::Host,
            "url" => Kind::Url,
            "service" => Kind::Service,
            "database" | "db" => Kind::Database,
            "repo" => Kind::Repo,
            "container" => Kind::Container,
            "process" => Kind::Process,
            "package" => Kind::Package,
            "program" | "command" => Kind::Program,
            _ => return None,
        })
    }
}

/// One thing a command does: `action` on `target` (of `kind`), on `host` when it runs on another machine.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Op {
    pub kind: Kind,
    pub target: String,
    pub action: Action,
    pub host: Option<String>,
}

impl Op {
    fn new(kind: Kind, target: impl Into<String>, action: Action) -> Op {
        Op {
            kind,
            target: target.into(),
            action,
            host: None,
        }
    }
}

impl fmt::Display for Op {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(
            f,
            "{} {} {}",
            self.action.as_str(),
            self.kind.as_str(),
            self.target
        )?;
        if let Some(h) = &self.host {
            write!(f, " on {h}")?;
        }
        Ok(())
    }
}

/// What a command line does. `unknown` holds the parts the parser does not know (with the reason); only those go to
/// a model.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Parsed {
    pub ops: Vec<Op>,
    pub unknown: Vec<String>,
    /// Local test servers the command starts (`php -S 127.0.0.1:8765`, `python -m http.server`, `npm run dev`,
    /// `node server.js`), each as the words that start it: a later stop of one of them is the step's own.
    pub servers: Vec<String>,
}

impl Parsed {
    /// Every part is known and only reads. This is the read-only test for remote commands.
    pub fn is_read_only(&self) -> bool {
        self.unknown.is_empty() && self.ops.iter().all(|o| o.action == Action::Read)
    }

    /// The hosts the command reaches.
    pub fn hosts(&self) -> Vec<String> {
        let mut v: Vec<String> = Vec::new();
        for o in &self.ops {
            if let Some(h) = &o.host
                && !v.contains(h)
            {
                v.push(h.clone());
            }
        }
        v
    }

    /// The strongest action in the command (Read when it has none).
    pub fn strongest(&self) -> Action {
        self.ops
            .iter()
            .map(|o| o.action)
            .max()
            .unwrap_or(Action::Read)
    }
}

/// Whether words name a part of a command the parser cannot read (`node running inline code`, `interactive php`,
/// `frobnicate --all`): the gate opens such a part only with a grant for those words, never as the project's own
/// command, so a grant question for it gets the same answer as the command.
pub fn is_unknown_part(t: &str) -> bool {
    let t = t.trim();
    const ENDS: [&str; 9] = [
        " running inline code",
        " running code from its input",
        " reading commands from its input",
        " running commands from its input",
        " with no path",
        " with no paths",
        " with no host",
        " with no address",
        " with no process",
    ];
    !t.is_empty()
        && (ENDS.iter().any(|e| t.ends_with(e))
            || t.starts_with("interactive ")
            || t.starts_with("nested too deep: ")
            || (t.starts_with("on ") && t.contains(": "))
            || parse(t).unknown.iter().any(|u| u == t))
}

/// Parses a command line.
pub fn parse(cmd: &str) -> Parsed {
    let mut p = Parser::default();
    p.line(cmd, 0);
    p.out
}

// --- lexing --------------------------------------------------------------------------------------------------------

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    W(String),
    Op(&'static str),
}

struct Lexed {
    toks: Vec<Tok>,
    /// Command substitutions, parsed as commands of their own.
    subs: Vec<String>,
}

fn lex(s: &str) -> Lexed {
    let ch: Vec<char> = s.chars().collect();
    let mut toks = Vec::new();
    let mut subs = Vec::new();
    let mut cur: Option<String> = None;
    let mut heredocs: Vec<String> = Vec::new();
    let mut i = 0;
    fn flush(cur: &mut Option<String>, toks: &mut Vec<Tok>) {
        if let Some(w) = cur.take() {
            toks.push(Tok::W(w));
        }
    }
    // Reads `$( … )` starting at the `(`; returns the inner text and the index after `)`.
    fn paren(ch: &[char], mut i: usize) -> (String, usize) {
        let mut depth = 0;
        let mut out = String::new();
        let mut q: Option<char> = None;
        while i < ch.len() {
            let c = ch[i];
            if let Some(qc) = q {
                if c == qc {
                    q = None;
                }
                out.push(c);
            } else if c == '\'' || c == '"' {
                q = Some(c);
                out.push(c);
            } else if c == '(' {
                depth += 1;
                if depth > 1 {
                    out.push(c);
                }
            } else if c == ')' {
                depth -= 1;
                if depth == 0 {
                    return (out, i + 1);
                }
                out.push(c);
            } else {
                out.push(c);
            }
            i += 1;
        }
        (out, i)
    }
    while i < ch.len() {
        let c = ch[i];
        match c {
            ' ' | '\t' | '\r' => {
                flush(&mut cur, &mut toks);
                i += 1;
            }
            '\n' => {
                flush(&mut cur, &mut toks);
                toks.push(Tok::Op(";"));
                i += 1;
                // Here-document bodies are data, not commands.
                for d in std::mem::take(&mut heredocs) {
                    while i < ch.len() {
                        let end = ch[i..]
                            .iter()
                            .position(|&x| x == '\n')
                            .map(|p| i + p)
                            .unwrap_or(ch.len());
                        let line: String = ch[i..end].iter().collect();
                        i = (end + 1).min(ch.len());
                        if line.trim() == d {
                            break;
                        }
                    }
                }
            }
            '#' if cur.is_none() => {
                while i < ch.len() && ch[i] != '\n' {
                    i += 1;
                }
            }
            '\'' => {
                let w = cur.get_or_insert_with(String::new);
                i += 1;
                while i < ch.len() && ch[i] != '\'' {
                    w.push(ch[i]);
                    i += 1;
                }
                i += 1;
            }
            '"' => {
                cur.get_or_insert_with(String::new);
                i += 1;
                while i < ch.len() && ch[i] != '"' {
                    if ch[i] == '\\'
                        && i + 1 < ch.len()
                        && matches!(ch[i + 1], '"' | '\\' | '$' | '`')
                    {
                        cur.as_mut().unwrap().push(ch[i + 1]);
                        i += 2;
                    } else if ch[i] == '$' && i + 1 < ch.len() && ch[i + 1] == '(' {
                        let (inner, ni) = paren(&ch, i + 1);
                        if !inner.starts_with('(') {
                            subs.push(inner.clone());
                        }
                        cur.as_mut().unwrap().push_str(&format!("$({inner})"));
                        i = ni;
                    } else if ch[i] == '`' {
                        let end = ch[i + 1..]
                            .iter()
                            .position(|&x| x == '`')
                            .map(|p| i + 1 + p)
                            .unwrap_or(ch.len());
                        subs.push(ch[i + 1..end].iter().collect());
                        i = end + 1;
                    } else {
                        cur.as_mut().unwrap().push(ch[i]);
                        i += 1;
                    }
                }
                i += 1;
            }
            '\\' => {
                if i + 1 < ch.len() {
                    if ch[i + 1] != '\n' {
                        cur.get_or_insert_with(String::new).push(ch[i + 1]);
                    }
                    i += 2;
                } else {
                    i += 1;
                }
            }
            '$' if i + 1 < ch.len() && ch[i + 1] == '(' => {
                let (inner, ni) = paren(&ch, i + 1);
                if !inner.starts_with('(') {
                    subs.push(inner.clone());
                }
                cur.get_or_insert_with(String::new)
                    .push_str(&format!("$({inner})"));
                i = ni;
            }
            '`' => {
                let end = ch[i + 1..]
                    .iter()
                    .position(|&x| x == '`')
                    .map(|p| i + 1 + p)
                    .unwrap_or(ch.len());
                subs.push(ch[i + 1..end].iter().collect());
                cur.get_or_insert_with(String::new).push_str("$(…)");
                i = end + 1;
            }
            '|' => {
                flush(&mut cur, &mut toks);
                if ch.get(i + 1) == Some(&'|') {
                    toks.push(Tok::Op("||"));
                    i += 2;
                } else {
                    toks.push(Tok::Op("|"));
                    i += if ch.get(i + 1) == Some(&'&') { 2 } else { 1 };
                }
            }
            '&' => {
                flush(&mut cur, &mut toks);
                match ch.get(i + 1) {
                    Some('&') => {
                        toks.push(Tok::Op("&&"));
                        i += 2;
                    }
                    Some('>') => {
                        let app = ch.get(i + 2) == Some(&'>');
                        toks.push(Tok::Op(">"));
                        i += if app { 3 } else { 2 };
                    }
                    _ => {
                        toks.push(Tok::Op(";"));
                        i += 1;
                    }
                }
            }
            ';' => {
                flush(&mut cur, &mut toks);
                toks.push(Tok::Op(";"));
                i += if ch.get(i + 1) == Some(&';') { 2 } else { 1 };
            }
            '(' | ')' if cur.is_none() => {
                toks.push(Tok::Op(";"));
                i += 1;
            }
            '>' | '<' => {
                // A word of digits right before is a file descriptor ("2>").
                if cur
                    .as_deref()
                    .is_some_and(|w| !w.is_empty() && w.chars().all(|d| d.is_ascii_digit()))
                {
                    cur = None;
                }
                flush(&mut cur, &mut toks);
                let n = ch.get(i + 1).copied();
                if c == '>' {
                    match n {
                        Some('>') => {
                            toks.push(Tok::Op(">"));
                            i += 2;
                        }
                        Some('&') => {
                            toks.push(Tok::Op(">&"));
                            i += 2;
                        }
                        Some('|') => {
                            toks.push(Tok::Op(">"));
                            i += 2;
                        }
                        _ => {
                            toks.push(Tok::Op(">"));
                            i += 1;
                        }
                    }
                } else if n == Some('<') && ch.get(i + 2) == Some(&'<') {
                    toks.push(Tok::Op("<<<"));
                    i += 3;
                } else if n == Some('<') {
                    i += 2;
                    if ch.get(i) == Some(&'-') {
                        i += 1;
                    }
                    while i < ch.len() && (ch[i] == ' ' || ch[i] == '\t') {
                        i += 1;
                    }
                    let mut d = String::new();
                    while i < ch.len()
                        && !ch[i].is_whitespace()
                        && !matches!(ch[i], ';' | '|' | '&' | ')')
                    {
                        if !matches!(ch[i], '\'' | '"' | '\\') {
                            d.push(ch[i]);
                        }
                        i += 1;
                    }
                    heredocs.push(d);
                    toks.push(Tok::Op("<<"));
                } else if n == Some('&') {
                    toks.push(Tok::Op(">&"));
                    i += 2;
                } else {
                    toks.push(Tok::Op("<"));
                    i += 1;
                }
            }
            _ => {
                cur.get_or_insert_with(String::new).push(c);
                i += 1;
            }
        }
    }
    flush(&mut cur, &mut toks);
    Lexed { toks, subs }
}

/// One simple command with its redirects.
#[derive(Default, Debug)]
struct Simple {
    words: Vec<String>,
    writes: Vec<String>,
    reads: Vec<String>,
    /// Stdin comes from a file, a here-document or a pipe.
    fed: bool,
    /// Stdin comes from a here-document or here-string (inline text).
    inline: bool,
}

// --- classifying ---------------------------------------------------------------------------------------------------

#[derive(Default)]
struct Parser {
    out: Parsed,
    /// Shell variables set earlier in the command: a plain value (`T=/e/site/tmp`, `pid=$!`) or a `mktemp` temp path
    /// (`d=$(mktemp -d)`), put in where `$name` comes later.
    vars: Vec<(String, String)>,
    /// The folder a `cd` earlier in the command moved to: relative paths after it are under it, not the project.
    cwd: Option<String>,
}

/// A Windows path that starts with its drive (`E:\Wnmp`, `e:/Wnmp`, `E:`).
pub fn is_drive_path(p: &str) -> bool {
    let b = p.as_bytes();
    b.len() >= 2
        && b[0].is_ascii_alphabetic()
        && b[1] == b':'
        && (b.len() == 2 || matches!(b[2], b'/' | b'\\'))
}

/// Whether a simple command starts a local test server: PHP's built-in server, Python's http.server, a package
/// script that serves (`npm run dev`, `npm start`), `npx serve`, or a Node/Deno/Bun script.
fn starts_server(name: &str, args: &[String]) -> bool {
    const SERVE: &[&str] = &["start", "dev", "serve", "preview"];
    match name {
        "php" => opt_value(args, &["-S"]).is_some(),
        n if n.starts_with("python") => opt_value(args, &["-m"])
            .is_some_and(|m| matches!(m.as_str(), "http.server" | "SimpleHTTPServer")),
        "npm" | "pnpm" | "yarn" | "bun" => {
            let p = plain(args, &["--prefix", "-C", "--dir", "--cwd"]);
            let script = match p.first().map(String::as_str) {
                Some("run" | "run-script") => p.get(1),
                _ => p.first(),
            };
            script.is_some_and(|s| SERVE.contains(&s.as_str()))
        }
        "npx" | "pnpx" | "bunx" => plain(args, &[]).first().is_some_and(|s| {
            matches!(s.as_str(), "serve" | "http-server" | "vite" | "live-server")
        }),
        "node" | "deno" | "nodemon" => plain(args, &[]).iter().any(|a| {
            [".js", ".mjs", ".cjs", ".ts"]
                .iter()
                .any(|e| a.ends_with(e))
        }),
        _ => false,
    }
}

/// `rel` as seen from `cwd`: an absolute or home path stays as it is.
fn under(cwd: &str, rel: &str) -> String {
    if rel.starts_with('/')
        || rel.starts_with('~')
        || rel == "-"
        || rel.is_empty()
        || is_drive_path(rel)
    {
        return rel.to_string();
    }
    let rel = rel.trim_start_matches("./");
    if rel == "." || rel.is_empty() {
        return cwd.to_string();
    }
    format!("{}/{rel}", cwd.trim_end_matches('/'))
}

/// Where `mktemp` with these arguments makes its file or folder: its template, inside -p/--tmpdir, else the system
/// temp folder.
fn mktemp_target(args: &[String]) -> String {
    let dir = opt_value(args, &["-p", "--tmpdir"]);
    let template = plain(args, &["-p", "--tmpdir", "--suffix"])
        .into_iter()
        .next();
    match (dir, template) {
        (Some(d), Some(t)) => format!("{}/{t}", d.trim_end_matches('/')),
        (Some(d), None) => format!("{}/tmp.XXXXXXXXXX", d.trim_end_matches('/')),
        (None, Some(t)) if t.contains('/') => t,
        (None, t) => std::env::temp_dir()
            .join(t.unwrap_or_else(|| "tmp.XXXXXXXXXX".into()))
            .to_string_lossy()
            .into_owned(),
    }
}

/// `$name` and `${name}` in a word replaced by `value` (a following letter, digit or `_` means another name).
fn put_var(word: &str, name: &str, value: &str) -> String {
    let mut out = word.replace(&format!("${{{name}}}"), value);
    let plain = format!("${name}");
    let mut from = 0;
    while let Some(at) = out[from..].find(&plain).map(|i| i + from) {
        let end = at + plain.len();
        if out[end..].starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            from = end;
            continue;
        }
        out.replace_range(at..end, value);
        from = at + value.len();
    }
    out
}

const SHELLS: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "fish"];
const INTERPRETERS: &[&str] = &[
    "python", "python3", "node", "ruby", "perl", "php", "deno", "bun",
];

/// Commands that only read, whatever their arguments (when they write, it is through a redirect, seen apart).
const READ_ONLY: &[&str] = &[
    "ls",
    "ll",
    "cat",
    "head",
    "tail",
    "less",
    "more",
    "grep",
    "egrep",
    "fgrep",
    "rg",
    "ag",
    "wc",
    "stat",
    "file",
    "df",
    "du",
    "ps",
    "pwd",
    "echo",
    "printf",
    "which",
    "whereis",
    "type",
    "whoami",
    "id",
    "uname",
    "hostname",
    "date",
    "uptime",
    "free",
    "top",
    "htop",
    "vmstat",
    "iostat",
    "lsof",
    "netstat",
    "ss",
    "ifconfig",
    "ping",
    "traceroute",
    "dig",
    "nslookup",
    "host",
    "printenv",
    "diff",
    "cmp",
    "sort",
    "uniq",
    "cut",
    "tr",
    "awk",
    "jq",
    "yq",
    "xxd",
    "hexdump",
    "od",
    "md5sum",
    "md5",
    "sha1sum",
    "sha256sum",
    "shasum",
    "base64",
    "tree",
    "readlink",
    "realpath",
    "basename",
    "dirname",
    "test",
    "[",
    "[[",
    "true",
    "false",
    "sleep",
    "seq",
    "column",
    "nl",
    "fold",
    "strings",
    "journalctl",
    "dmesg",
    "getent",
    "groups",
    "last",
    "w",
    "who",
    "locale",
    "nproc",
    "lscpu",
    "lsblk",
    "sw_vers",
    "system_profiler",
    "mdfind",
    "mdls",
    "vm_stat",
    "pgrep",
    "pidof",
    "cd",
    "pushd",
    "popd",
    "export",
    "set",
    "unset",
    "exit",
    "return",
    "wait",
    "read",
    ":",
    "true",
    "sysctl",
    "lsb_release",
    "openssl",
    "nc",
    "whois",
    "curl-config",
    "zcat",
    "zgrep",
    "bzcat",
    "xzcat",
    "fd",
    "tac",
    "rev",
    "expr",
    "bc",
    "shift",
    "local",
    "declare",
    "alias",
];

/// Read commands whose first plain word is a pattern or a script, not a path.
const PATTERN_FIRST: &[&str] = &[
    "grep", "egrep", "fgrep", "rg", "ag", "awk", "jq", "yq", "zgrep",
];

fn base(w: &str) -> &str {
    w.rsplit(['/', '\\']).next().unwrap_or(w)
}

/// A program that only reads, whatever its arguments (`grep -i login` searches for a word; it signs nobody in).
pub fn only_reads(program: &str) -> bool {
    let n = base(program).to_lowercase();
    let n = n.strip_suffix(".exe").unwrap_or(&n);
    READ_ONLY.contains(&n)
}

/// Plain words of `args` (options left out). `with_value` options take the next word as their value.
fn plain(args: &[String], with_value: &[&str]) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    let mut opts = true;
    while i < args.len() {
        let a = &args[i];
        if opts && a == "--" {
            opts = false;
        } else if opts && a.starts_with('-') && a.len() > 1 {
            if with_value.contains(&a.as_str()) {
                i += 1;
            }
        } else {
            out.push(a.clone());
        }
        i += 1;
    }
    out
}

fn has(args: &[String], flags: &[&str]) -> bool {
    args.iter().any(|a| flags.contains(&a.as_str()))
}

/// A short flag letter set anywhere in a cluster ("-rf" has 'f').
fn has_short(args: &[String], letter: char) -> bool {
    args.iter()
        .any(|a| a.starts_with('-') && !a.starts_with("--") && a[1..].contains(letter))
}

/// The value of an option: "-X POST", "-XPOST", "--request=POST", "--request POST".
fn opt_value(args: &[String], names: &[&str]) -> Option<String> {
    for (i, a) in args.iter().enumerate() {
        for n in names {
            if a == n {
                return args.get(i + 1).cloned();
            }
            if n.starts_with("--") {
                if let Some(v) = a.strip_prefix(&format!("{n}=")) {
                    return Some(v.to_string());
                }
            } else if n.len() == 2 && a.starts_with(n) && a.len() > 2 && !a.starts_with("--") {
                return Some(a[2..].to_string());
            }
        }
    }
    None
}

/// `[user@]host:path` → (host, path). A Windows drive ("C:\…") is not a host.
fn remote_spec(s: &str) -> Option<(String, String)> {
    let colon = s.find(':')?;
    let before = &s[..colon];
    if before.is_empty() || before.contains('/') || before.contains('\\') || before.len() == 1 {
        return None;
    }
    let host = before.rsplit('@').next().unwrap_or(before).to_string();
    let path = s[colon + 1..].to_string();
    Some((host, if path.is_empty() { "~".into() } else { path }))
}

fn url_host(u: &str) -> Option<String> {
    let rest = u.split_once("://").map(|(_, r)| r).unwrap_or(u);
    let hostport = rest.split(['/', '?', '#']).next()?;
    let host = hostport.rsplit('@').next()?;
    let host = if host.starts_with('[') {
        host.split(']').next().map(|h| h.trim_start_matches('['))?
    } else {
        host.split(':').next()?
    };
    (!host.is_empty()).then(|| host.to_string())
}

/// What an SQL text does: read, write, or delete (drop, truncate, delete with no where).
pub fn sql_action(sql: &str) -> Action {
    let mut worst = Action::Read;
    for stmt in sql.split(';') {
        let first = stmt.split_whitespace().next().unwrap_or("").to_lowercase();
        let a = match first.as_str() {
            "" | "select" | "show" | "describe" | "desc" | "explain" | "use" | "with" | "\\d"
            | "\\dt" | "\\l" | "pragma" | ".tables" | ".schema" | "begin" | "commit"
            | "rollback" => Action::Read,
            "drop" | "truncate" => Action::Delete,
            "delete" => {
                if stmt.to_lowercase().contains(" where ") {
                    Action::Write
                } else {
                    Action::Delete
                }
            }
            _ => Action::Write,
        };
        worst = worst.max(a);
    }
    worst
}

impl Parser {
    fn op(&mut self, mut o: Op) {
        // The null device (`/dev/null`, `nul`) is nowhere: no read, write or delete of it is a file.
        if o.kind == Kind::Path && o.host.is_none() && is_null_device(&o.target) {
            return;
        }
        if o.kind == Kind::Path
            && o.host.is_none()
            && let Some(c) = &self.cwd
        {
            o.target = under(c, &o.target);
        }
        if !self.out.ops.contains(&o) {
            self.out.ops.push(o);
        }
    }

    fn unknown(&mut self, what: impl Into<String>) {
        self.out.unknown.push(what.into());
    }

    fn line(&mut self, cmd: &str, depth: usize) {
        if depth > 6 {
            self.unknown(format!("nested too deep: {cmd}"));
            return;
        }
        let lx = lex(cmd);
        for s in lx.subs {
            self.line(&s, depth + 1);
        }
        // Split into pipelines of simple commands.
        let mut pipeline: Vec<Simple> = vec![Simple::default()];
        let mut toks = lx.toks.into_iter().peekable();
        while let Some(t) = toks.next() {
            match t {
                Tok::W(w) => pipeline.last_mut().unwrap().words.push(w),
                Tok::Op("|") => {
                    pipeline.push(Simple {
                        fed: true,
                        ..Default::default()
                    });
                }
                Tok::Op(";") | Tok::Op("&&") | Tok::Op("||") => {
                    self.pipeline(std::mem::take(&mut pipeline), depth);
                    pipeline.push(Simple::default());
                }
                Tok::Op(">") => {
                    if let Some(Tok::W(f)) = toks.next() {
                        pipeline.last_mut().unwrap().writes.push(f);
                    }
                }
                Tok::Op(">&") => {
                    // `2>&1`, `>&2`: descriptors, not files (a word that is no number is a file).
                    if let Some(Tok::W(f)) = toks.next()
                        && !f.chars().all(|c| c.is_ascii_digit() || c == '-')
                    {
                        pipeline.last_mut().unwrap().writes.push(f);
                    }
                }
                Tok::Op("<") => {
                    if let Some(Tok::W(f)) = toks.next() {
                        let s = pipeline.last_mut().unwrap();
                        s.reads.push(f);
                        s.fed = true;
                    }
                }
                Tok::Op("<<<") => {
                    toks.next();
                    let s = pipeline.last_mut().unwrap();
                    s.fed = true;
                    s.inline = true;
                }
                Tok::Op("<<") => {
                    let s = pipeline.last_mut().unwrap();
                    s.fed = true;
                    s.inline = true;
                }
                Tok::Op(_) => {}
            }
        }
        self.pipeline(pipeline, depth);
    }

    fn pipeline(&mut self, cmds: Vec<Simple>, depth: usize) {
        for mut s in cmds {
            // A variable set before this part stands for its value.
            for (name, value) in &self.vars {
                for w in s
                    .words
                    .iter_mut()
                    .chain(s.writes.iter_mut())
                    .chain(s.reads.iter_mut())
                {
                    *w = put_var(w, name, value);
                }
            }
            self.remember_vars(&s.words);
            self.follow_cd(&s.words);
            for f in &s.writes {
                if !matches!(
                    f.as_str(),
                    "/dev/null" | "/dev/stdout" | "/dev/stderr" | "/dev/tty" | "-"
                ) {
                    self.op(Op::new(Kind::Path, f.clone(), Action::Write));
                }
            }
            for f in &s.reads {
                self.op(Op::new(Kind::Path, f.clone(), Action::Read));
            }
            if !s.words.is_empty() {
                self.simple(&s.words, &s, depth);
            }
        }
    }

    /// `cd dir`, `pushd dir`, `popd`: where relative paths in the parts after it are.
    fn follow_cd(&mut self, words: &[String]) {
        let Some(first) = words.first() else { return };
        match first.as_str() {
            "cd" | "pushd" | "chdir" => {
                let to = words[1..].iter().find(|w| !w.starts_with('-') || *w == "-");
                let next = match to.map(String::as_str) {
                    None => "~".to_string(),
                    Some("-") => {
                        self.unknown("cd - (back to a folder the gate cannot tell)");
                        return;
                    }
                    Some(d) => match &self.cwd {
                        Some(c) => under(c, d),
                        None => d.to_string(),
                    },
                };
                if next.contains('$') || next.contains('`') {
                    self.unknown(format!("cd {next} (a folder the gate cannot tell)"));
                }
                self.cwd = Some(next);
            }
            "popd" => self.cwd = None,
            _ => {}
        }
    }

    /// `T=/e/site/tmp` (alone, or after `export`/`local`/`declare`/`readonly`), `pid=$!`, and `d=$(mktemp -d)` (also
    /// in front of a command): `$T` in the parts after it is that value. A value that still holds another variable or
    /// a command's output is forgotten, so the gate never reads a guess.
    fn remember_vars(&mut self, words: &[String]) {
        let words = match words.first().map(String::as_str) {
            Some("export" | "local" | "declare" | "readonly" | "typeset") => &words[1..],
            _ => words,
        };
        let is_assign = |w: &String| {
            w.split_once('=').is_some_and(|(n, _)| {
                !n.is_empty() && n.chars().all(|c| c.is_alphanumeric() || c == '_')
            })
        };
        // `T=x cmd $T` sets T for cmd only (and `$T` is read before it is set): a plain value counts only alone.
        let alone = !words.is_empty() && words.iter().all(is_assign);
        for w in words {
            let Some((name, value)) = w.split_once('=') else {
                break;
            };
            if name.is_empty() || !name.chars().all(|c| c.is_alphanumeric() || c == '_') {
                break;
            }
            let inner = value.strip_prefix("$(").and_then(|v| v.strip_suffix(')'));
            let words: Vec<String> = inner
                .map(|i| {
                    lex(i)
                        .toks
                        .into_iter()
                        .filter_map(|t| match t {
                            Tok::W(w) => Some(w),
                            _ => None,
                        })
                        .collect()
                })
                .unwrap_or_default();
            self.vars.retain(|(n, _)| n != name);
            if let Some(first) = words.first()
                && matches!(base(first), "mktemp" | "gmktemp")
                && words.len() == lex(inner.unwrap_or("")).toks.len()
            {
                self.vars
                    .push((name.to_string(), mktemp_target(&words[1..])));
            } else if alone && (value == "$!" || !(value.contains('$') || value.contains('`'))) {
                self.vars.push((name.to_string(), value.to_string()));
            }
        }
    }

    fn simple(&mut self, words: &[String], s: &Simple, depth: usize) {
        // Shell keywords and assignments in front.
        let mut k = 0;
        while k < words.len() {
            let w = words[k].as_str();
            if matches!(
                w,
                "if" | "then"
                    | "else"
                    | "elif"
                    | "do"
                    | "while"
                    | "until"
                    | "!"
                    | "{"
                    | "time"
                    | "fi"
                    | "done"
                    | "esac"
                    | "}"
            ) || (w.contains('=')
                && !w.starts_with('-')
                && !w.starts_with('=')
                && w.split('=')
                    .next()
                    .is_some_and(|n| n.chars().all(|c| c.is_alphanumeric() || c == '_')))
            {
                k += 1;
            } else {
                break;
            }
        }
        let words = &words[k..];
        let Some(first) = words.first() else { return };
        let name = base(first).to_lowercase();
        let name = name.strip_suffix(".exe").unwrap_or(&name).to_string();
        let args = &words[1..];
        if matches!(name.as_str(), "for" | "case" | "select" | "function" | "in")
            || name.ends_with("()")
        {
            return;
        }
        if starts_server(&name, args) {
            let w = words.join(" ");
            if !self.out.servers.contains(&w) {
                self.out.servers.push(w);
            }
        }
        match name.as_str() {
            // Wrappers: the command after them is what runs.
            "sudo" | "doas" => {
                let rest = skip_opts(args, &["-u", "-g", "-C", "-h", "-p", "-U", "-r", "-t"]);
                if rest.is_empty() {
                    self.op(Op::new(Kind::Program, "sudo", Action::Read));
                } else {
                    self.simple(rest, s, depth);
                }
            }
            "env" => {
                let rest = skip_opts(args, &["-u", "-C", "-S"]);
                let start = rest
                    .iter()
                    .position(|w| !w.contains('='))
                    .unwrap_or(rest.len());
                if start == rest.len() {
                    self.op(Op::new(Kind::Program, "env", Action::Read));
                } else {
                    self.simple(&rest[start..], s, depth);
                }
            }
            "nohup" | "exec" | "command" | "builtin" | "caffeinate" | "stdbuf" | "unbuffer" => {
                let rest = skip_opts(args, &["-i", "-o", "-e", "-t", "-w"]);
                if !rest.is_empty() {
                    self.simple(rest, s, depth);
                }
            }
            "nice" | "ionice" => {
                let rest = skip_opts(args, &["-n", "-c", "-p"]);
                if !rest.is_empty() {
                    self.simple(rest, s, depth);
                }
            }
            "timeout" | "gtimeout" => {
                let rest = skip_opts(args, &["-s", "-k", "--signal", "--kill-after"]);
                if rest.len() > 1 {
                    self.simple(&rest[1..], s, depth);
                }
            }
            "watch" => {
                let rest = skip_opts(args, &["-n", "--interval", "-d"]);
                if !rest.is_empty() {
                    self.line(&rest.join(" "), depth + 1);
                }
            }
            "xargs" => {
                let rest = skip_opts(args, &["-n", "-I", "-P", "-L", "-d", "-s", "-E", "-a"]);
                if rest.is_empty() {
                    self.op(Op::new(Kind::Program, "echo", Action::Read));
                } else {
                    let mut v = rest.to_vec();
                    if v.len() == 1 {
                        v.push("(piped list)".into());
                    }
                    self.simple(&v, s, depth);
                }
            }
            n if SHELLS.contains(&n) => self.shell(n, args, s, depth),
            "eval" => self.line(&args.join(" "), depth + 1),
            "source" | "." => {
                for f in plain(args, &[]) {
                    self.op(Op::new(Kind::Program, f, Action::Run));
                }
            }
            "ssh" => self.ssh(args, s, depth),
            "scp" => self.copy_remote(
                args,
                &["-P", "-i", "-o", "-F", "-J", "-l", "-S", "-c"],
                false,
            ),
            "rsync" => self.rsync(args),
            "curl" => self.curl(args),
            "wget" => self.wget(args),
            "systemctl" => self.systemctl(args),
            "service" => self.service(args),
            "launchctl" => self.launchctl(args),
            "nginx" | "apachectl" | "apache2ctl" | "httpd" | "php-fpm" | "caddy" => {
                self.web_server(&name, args)
            }
            "git" => self.git(args),
            "docker" | "podman" => self.docker(args, false),
            "docker-compose" | "podman-compose" => self.docker(args, true),
            "mysql" | "mariadb" => self.mysql(args, s),
            "mysqldump" | "mariadb-dump" | "pg_dump" | "pg_dumpall" => {
                let db = plain(
                    args,
                    &[
                        "-h", "-u", "-p", "-P", "-U", "-d", "--host", "--user", "-f", "--port",
                    ],
                )
                .first()
                .cloned()
                .unwrap_or_else(|| "(all)".into());
                let mut o = Op::new(Kind::Database, db, Action::Read);
                o.host = opt_value(args, &["-h", "--host"]).filter(|h| !is_local_host(h));
                self.op(o);
            }
            "psql" => self.psql(args, s),
            "sqlite3" | "sqlite" => {
                let p = plain(args, &["-cmd", "-separator", "-nullvalue"]);
                let db = p.first().cloned().unwrap_or_else(|| ":memory:".into());
                let action = match p.get(1) {
                    Some(sql) => sql_action(sql),
                    None if has(args, &["-readonly"]) => Action::Read,
                    None => Action::Write,
                };
                self.op(Op::new(Kind::Database, db, action));
            }
            "redis-cli" => self.redis(args),
            "sed" | "gsed" | "perl"
                if name != "perl" || has_short(args, 'i') || has_short(args, 'p') =>
            {
                self.sed(&name, args, s, depth)
            }
            "php" => self.php(args, s),
            n if INTERPRETERS.contains(&n) || n.starts_with("python3.") => {
                self.interpreter(n, args, s)
            }
            "npm" | "pnpm" | "yarn" | "bun" => self.node_pm(&name, args),
            "npx" | "pnpx" | "bunx" => self.op(Op::new(
                Kind::Program,
                format!("{name} {}", args.first().cloned().unwrap_or_default()),
                Action::Run,
            )),
            "cargo" => self.cargo(args),
            "flutter" | "dart" => self.flutter(&name, args),
            "go" => self.go(args),
            "composer" => {
                let sub = plain(args, &["-d", "--working-dir"])
                    .first()
                    .cloned()
                    .unwrap_or_default();
                let a = match sub.as_str() {
                    "install" | "require" | "remove" | "update" | "upgrade" | "dump-autoload"
                    | "create-project" => Action::Write,
                    "show" | "outdated" | "validate" | "diagnose" | "licenses" | "depends"
                    | "why" | "audit" => Action::Read,
                    _ => Action::Run,
                };
                self.pkg_or_run(&name, &sub, a, args.iter().any(|a| a == "global"));
            }
            "pip" | "pip3" | "pipx" | "uv" | "poetry" | "gem" | "brew" | "apt" | "apt-get"
            | "dnf" | "yum" | "pacman" | "apk" | "snap" | "port" => self.sys_pm(&name, args),
            "pytest" | "phpunit" | "jest" | "vitest" | "mocha" | "make" | "cmake" | "ninja"
            | "gradle" | "gradlew" | "mvn" | "dotnet" | "tsc" | "eslint" | "prettier"
            | "phpstan" | "psalm" | "rustc" | "rustfmt" | "clippy-driver" | "swift"
            | "xcodebuild" | "tox" | "ruff" | "mypy" | "black" | "pint" | "artisan" | "vite"
            | "webpack" | "esbuild" | "tauri" | "rspec" | "bundle" | "rake" | "java" | "javac"
            | "gcc" | "clang" | "cc" | "g++" | "ld" | "pod" | "xcrun" | "ctest" => {
                self.op(Op::new(Kind::Program, first.clone(), Action::Run));
            }
            "rm" | "rmdir" | "unlink" | "del" | "erase" | "shred" | "srm" | "trash" => {
                let paths = plain(args, &[]);
                if paths.is_empty() {
                    self.unknown(format!("{name} with no path"));
                }
                for p in paths {
                    self.op(Op::new(Kind::Path, p, Action::Delete));
                }
            }
            "mv" | "move" | "rename" => {
                let p = plain(args, &["-t", "-S"]);
                if let Some((dest, srcs)) = p.split_last() {
                    for s in srcs {
                        self.op(Op::new(Kind::Path, s.clone(), Action::Delete));
                    }
                    self.op(Op::new(Kind::Path, dest.clone(), Action::Write));
                }
            }
            "cp" | "copy" | "ditto" | "install" => {
                let p = plain(args, &["-t", "-S", "-m", "-o", "-g"]);
                if let Some((dest, srcs)) = p.split_last() {
                    for s in srcs {
                        self.op(Op::new(Kind::Path, s.clone(), Action::Read));
                    }
                    self.op(Op::new(Kind::Path, dest.clone(), Action::Write));
                }
            }
            "ln" => {
                let p = plain(args, &["-t", "-S"]);
                if let Some(dest) = p.last() {
                    self.op(Op::new(Kind::Path, dest.clone(), Action::Write));
                }
            }
            "mkdir" | "touch" | "truncate" | "mkfifo" | "md" => {
                for p in plain(args, &["-m", "-s", "-d", "-r", "-t"]) {
                    self.op(Op::new(Kind::Path, p, Action::Write));
                }
            }
            // A temp file or folder: where its template or -p/--tmpdir puts it, else in the system temp folder.
            "mktemp" | "gmktemp" => {
                self.op(Op::new(Kind::Path, mktemp_target(args), Action::Write));
            }
            "chmod" | "chown" | "chgrp" | "chattr" | "xattr" | "setfacl" => {
                let p = plain(args, &["--reference", "-w", "-d"]);
                let paths = if name == "xattr" {
                    &p[..]
                } else {
                    p.get(1..).unwrap_or(&[])
                };
                for x in paths {
                    self.op(Op::new(Kind::Path, x.clone(), Action::Write));
                }
            }
            "tee" => {
                for p in plain(args, &[]) {
                    self.op(Op::new(Kind::Path, p, Action::Write));
                }
            }
            "dd" => {
                for a in args {
                    if let Some(f) = a.strip_prefix("of=") {
                        self.op(Op::new(Kind::Path, f, Action::Write));
                    } else if let Some(f) = a.strip_prefix("if=") {
                        self.op(Op::new(Kind::Path, f, Action::Read));
                    }
                }
            }
            "tar" | "gtar" | "bsdtar" => self.tar(args),
            "unzip" => {
                let dest = opt_value(args, &["-d"]).unwrap_or_else(|| ".".into());
                let p = plain(args, &["-d", "-x"]);
                if has_short(args, 'l') || has_short(args, 't') {
                    for x in p {
                        self.op(Op::new(Kind::Path, x, Action::Read));
                    }
                } else {
                    if let Some(z) = p.first() {
                        self.op(Op::new(Kind::Path, z.clone(), Action::Read));
                    }
                    self.op(Op::new(Kind::Path, dest, Action::Write));
                }
            }
            "zip" | "gzip" | "gunzip" | "bzip2" | "xz" | "zstd" => {
                let p = plain(args, &["-x", "-i"]);
                if name == "zip" {
                    if let Some(z) = p.first() {
                        self.op(Op::new(Kind::Path, z.clone(), Action::Write));
                    }
                } else if has_short(args, 'c') || has_short(args, 'l') || has_short(args, 't') {
                    for x in p {
                        self.op(Op::new(Kind::Path, x, Action::Read));
                    }
                } else {
                    for x in p {
                        self.op(Op::new(Kind::Path, x, Action::Write));
                    }
                }
            }
            "find" => self.find(args, s, depth),
            "kill" | "pkill" | "killall" | "taskkill" | "skill" => self.kill(&name, args),
            "crontab" => {
                let a = if has(args, &["-l"]) {
                    Action::Read
                } else if has(args, &["-r"]) {
                    Action::Delete
                } else {
                    Action::Write
                };
                self.op(Op::new(Kind::Service, "crontab", a));
            }
            "defaults" => {
                let a = match args.first().map(String::as_str) {
                    Some("read") | Some("domains") | Some("find") | Some("read-type") => {
                        Action::Read
                    }
                    Some("delete") => Action::Delete,
                    _ => Action::Write,
                };
                self.op(Op::new(Kind::Program, "defaults", a));
            }
            "open" | "xdg-open" | "start" => {
                self.op(Op::new(
                    Kind::Program,
                    format!("open {}", args.last().cloned().unwrap_or_default()),
                    Action::Run,
                ));
            }
            "mail" | "mailx" | "sendmail" | "mutt" | "msmtp" | "swaks" => {
                // Mail to a catcher on this machine (Mailpit, MailHog on localhost) is a local test, not mail to
                // people (owner, 2026-12-08).
                let server = opt_value(args, &["--server", "-s", "--host"])
                    .filter(|_| matches!(name.as_str(), "swaks" | "msmtp"))
                    .map(|v| v.split(':').next().unwrap_or("").to_string());
                match server {
                    Some(h) if is_local_host(&h) => self.op(Op::new(
                        Kind::Url,
                        format!("smtp://{h} (a local mail catcher)"),
                        Action::Write,
                    )),
                    _ => self.op(Op::new(Kind::Program, name.clone(), Action::Send)),
                }
            }
            "mount" | "umount" => {
                let a = if args.is_empty() {
                    Action::Read
                } else {
                    Action::Write
                };
                self.op(Op::new(Kind::Program, name.clone(), a));
            }
            "reboot" | "shutdown" | "halt" | "poweroff" => {
                self.op(Op::new(Kind::Host, "this machine", Action::Restart));
            }
            n if READ_ONLY.contains(&n) => {
                let p = plain(
                    args,
                    &[
                        "-n",
                        "-e",
                        "-f",
                        "-m",
                        "-A",
                        "-B",
                        "-C",
                        "-c",
                        "-k",
                        "-t",
                        "-d",
                        "-o",
                        "-u",
                        "-p",
                        "-g",
                        "-s",
                        "-L",
                        "--max-count",
                        "--include",
                        "--exclude",
                        "-type",
                        "-name",
                        "-l",
                    ],
                );
                let skip = usize::from(PATTERN_FIRST.contains(&n));
                let path_args = matches!(
                    n,
                    "cat"
                        | "head"
                        | "tail"
                        | "less"
                        | "more"
                        | "grep"
                        | "egrep"
                        | "fgrep"
                        | "rg"
                        | "ag"
                        | "wc"
                        | "stat"
                        | "file"
                        | "ls"
                        | "ll"
                        | "du"
                        | "diff"
                        | "cmp"
                        | "tree"
                        | "zcat"
                        | "zgrep"
                        | "tac"
                        | "md5sum"
                        | "sha256sum"
                        | "shasum"
                        | "base64"
                        | "strings"
                );
                if path_args && p.len() > skip {
                    for x in &p[skip..] {
                        self.op(Op::new(Kind::Path, x.clone(), Action::Read));
                    }
                } else {
                    self.op(Op::new(Kind::Program, n, Action::Read));
                }
            }
            _ => {
                // A script of the project, run by path.
                if first.starts_with("./")
                    || first.starts_with("../")
                    || first.contains("/bin/")
                    || first.ends_with(".sh")
                {
                    self.op(Op::new(Kind::Program, first.clone(), Action::Run));
                } else {
                    self.unknown(words.join(" "));
                }
            }
        }
    }

    fn shell(&mut self, n: &str, args: &[String], s: &Simple, depth: usize) {
        if let Some(code) = opt_value(args, &["-c"]) {
            self.line(&code, depth + 1);
            return;
        }
        let p = plain(args, &["-o", "-O"]);
        if let Some(script) = p.first() {
            self.op(Op::new(Kind::Program, script.clone(), Action::Run));
        } else if s.fed {
            self.unknown(format!("{n} reading commands from its input"));
        } else {
            self.unknown(format!("interactive {n}"));
        }
    }

    fn interpreter(&mut self, n: &str, args: &[String], s: &Simple) {
        if has(args, &["--version", "-V", "--help", "-v"]) && args.len() == 1 {
            self.op(Op::new(Kind::Program, n, Action::Read));
            return;
        }
        if let Some(m) = opt_value(args, &["-m"]) {
            self.op(Op::new(Kind::Program, format!("{n} -m {m}"), Action::Run));
            return;
        }
        if has(args, &["-c", "-e", "-E", "--eval", "-p", "-r"]) {
            self.unknown(format!("{n} running inline code"));
            return;
        }
        match plain(args, &["-W", "-X"]).first() {
            Some(f) => self.op(Op::new(Kind::Program, f.clone(), Action::Run)),
            None if s.fed => self.unknown(format!("{n} running code from its input")),
            None => self.unknown(format!("interactive {n}")),
        }
    }

    fn php(&mut self, args: &[String], s: &Simple) {
        if has(
            args,
            &[
                "-v",
                "--version",
                "-m",
                "-i",
                "--ini",
                "-l",
                "--syntax-check",
                "--ri",
                "--re",
            ],
        ) {
            for f in plain(args, &["-d", "-c"]) {
                self.op(Op::new(Kind::Path, f, Action::Read));
            }
            self.op(Op::new(Kind::Program, "php", Action::Read));
            return;
        }
        if has(args, &["-r"]) {
            self.unknown("php running inline code");
            return;
        }
        match plain(args, &["-d", "-c", "-f", "-S", "-t"]).first() {
            Some(f) => {
                let target = if base(f) == "artisan" {
                    format!(
                        "artisan {}",
                        plain(args, &["-d", "-c"])
                            .get(1)
                            .cloned()
                            .unwrap_or_default()
                    )
                } else {
                    f.clone()
                };
                self.op(Op::new(Kind::Program, target, Action::Run))
            }
            None if opt_value(args, &["-S"]).is_some() => {
                self.op(Op::new(Kind::Program, "php -S", Action::Run))
            }
            None if s.fed => self.unknown("php running code from its input"),
            None => self.unknown("interactive php"),
        }
    }

    fn ssh(&mut self, args: &[String], s: &Simple, depth: usize) {
        let vals = [
            "-p", "-i", "-l", "-o", "-F", "-J", "-L", "-R", "-D", "-E", "-b", "-c", "-e", "-m",
            "-O", "-Q", "-S", "-W", "-w", "-B",
        ];
        let mut i = 0;
        while i < args.len() && args[i].starts_with('-') {
            if vals.contains(&args[i].as_str()) {
                i += 1;
            }
            i += 1;
        }
        let Some(dest) = args.get(i) else {
            self.unknown("ssh with no host");
            return;
        };
        let host = dest.rsplit('@').next().unwrap_or(dest).to_string();
        let remote = &args[i + 1..];
        if remote.is_empty() {
            if s.fed {
                self.unknown(format!("ssh {host} running commands from its input"));
            } else {
                self.unknown(format!("interactive ssh to {host}"));
            }
            return;
        }
        let mut inner = Parser::default();
        inner.line(&remote.join(" "), depth + 1);
        // A remote shell reading a here-document runs what is in it: not known here.
        for mut o in inner.out.ops {
            if o.host.is_none() {
                o.host = Some(host.clone());
            }
            self.op(o);
        }
        for u in inner.out.unknown {
            self.unknown(format!("on {host}: {u}"));
        }
    }

    fn copy_remote(&mut self, args: &[String], vals: &[&str], delete: bool) {
        let dry = has(args, &["-n", "--dry-run"])
            || (has_short(args, 'n') && !args.iter().any(|a| a == "-e"));
        let p = plain(args, vals);
        let Some((dest, srcs)) = p.split_last() else {
            self.unknown("copy with no paths");
            return;
        };
        for src in srcs {
            match remote_spec(src) {
                Some((h, path)) => self.op(Op {
                    kind: Kind::Path,
                    target: path,
                    action: Action::Read,
                    host: Some(h),
                }),
                None => self.op(Op::new(Kind::Path, src.clone(), Action::Read)),
            }
        }
        let (host, path) = match remote_spec(dest) {
            Some((h, p)) => (Some(h), p),
            None => (None, dest.clone()),
        };
        let write = if dry {
            Action::Read
        } else if host.is_some() {
            Action::Deploy
        } else {
            Action::Write
        };
        self.op(Op {
            kind: Kind::Path,
            target: path.clone(),
            action: write,
            host: host.clone(),
        });
        if delete && !dry {
            self.op(Op {
                kind: Kind::Path,
                target: path,
                action: Action::Delete,
                host,
            });
        }
    }

    fn rsync(&mut self, args: &[String]) {
        let delete = args
            .iter()
            .any(|a| a.starts_with("--delete") || a == "--remove-source-files");
        let vals = [
            "-e",
            "--rsh",
            "--exclude",
            "--include",
            "--filter",
            "-f",
            "--chmod",
            "--port",
            "--password-file",
            "--log-file",
            "--exclude-from",
            "--include-from",
            "--files-from",
            "-T",
            "--temp-dir",
            "--backup-dir",
            "--rsync-path",
            "--chown",
            "--timeout",
            "-B",
            "--block-size",
            "--bwlimit",
            "-M",
            "--remote-option",
        ];
        // `-n` inside a cluster like "-avzn" is a dry run too.
        let dry = has(args, &["--dry-run"])
            || args
                .iter()
                .any(|a| a.starts_with('-') && !a.starts_with("--") && a.contains('n'));
        let mut a = args.to_vec();
        if dry {
            a.push("--dry-run".into());
        }
        self.copy_remote(&a, &vals, delete);
    }

    fn curl(&mut self, args: &[String]) {
        let vals = [
            "-X",
            "--request",
            "-d",
            "--data",
            "--data-raw",
            "--data-binary",
            "--data-urlencode",
            "-F",
            "--form",
            "-H",
            "--header",
            "-o",
            "--output",
            "-u",
            "--user",
            "-A",
            "--user-agent",
            "-e",
            "--referer",
            "-b",
            "--cookie",
            "-c",
            "--cookie-jar",
            "-T",
            "--upload-file",
            "-w",
            "--write-out",
            "-m",
            "--max-time",
            "--connect-timeout",
            "-x",
            "--proxy",
            "--retry",
            "-K",
            "--config",
            "-r",
            "--range",
            "--resolve",
            "--cacert",
            "--cert",
            "--key",
            "-E",
            "--json",
            "--url",
            "--retry-delay",
            "--max-redirs",
            "-Y",
            "-y",
            "--limit-rate",
            "--interface",
            "-z",
            "--oauth2-bearer",
            "--data-ascii",
            "--form-string",
            "--unix-socket",
        ];
        let mut urls: Vec<String> = plain(args, &vals);
        if let Some(u) = opt_value(args, &["--url"]) {
            urls.push(u);
        }
        let method = opt_value(args, &["-X", "--request"])
            .map(|m| m.to_uppercase())
            .unwrap_or_else(|| {
                if args.iter().any(|a| {
                    matches!(
                        a.as_str(),
                        "-d" | "-F" | "--form" | "--json" | "--form-string"
                    ) || a.starts_with("--data")
                        || (a.starts_with("-d") && a.len() > 2 && !a.starts_with("--"))
                }) {
                    "POST".into()
                } else if has(args, &["-T", "--upload-file"]) {
                    "PUT".into()
                } else {
                    "GET".into()
                }
            });
        let action = if matches!(method.as_str(), "GET" | "HEAD" | "OPTIONS") {
            Action::Read
        } else {
            Action::Write
        };
        for u in &urls {
            let mut o = Op::new(Kind::Url, u.clone(), action);
            o.host = url_host(u).filter(|h| !is_local_host(h));
            self.op(o);
        }
        if urls.is_empty() {
            self.unknown("curl with no address");
        }
        if let Some(f) = opt_value(args, &["-o", "--output"])
            && f != "-"
            && f != "/dev/null"
        {
            self.op(Op::new(Kind::Path, f, Action::Write));
        }
        if has(args, &["-O", "--remote-name"]) {
            for u in &urls {
                let name = u.rsplit('/').next().unwrap_or("download").to_string();
                self.op(Op::new(Kind::Path, name, Action::Write));
            }
        }
    }

    fn wget(&mut self, args: &[String]) {
        let vals = [
            "-O",
            "--output-document",
            "-o",
            "--output-file",
            "--post-data",
            "--post-file",
            "--method",
            "--body-data",
            "--body-file",
            "--header",
            "-U",
            "--user-agent",
            "-P",
            "--directory-prefix",
            "-t",
            "--tries",
            "-T",
            "--timeout",
            "--user",
            "--password",
            "-e",
            "--execute",
            "-a",
            "--append-output",
        ];
        let urls = plain(args, &vals);
        let posts = args
            .iter()
            .any(|a| a.starts_with("--post-") || a.starts_with("--body-"));
        let method = opt_value(args, &["--method"]).map(|m| m.to_uppercase());
        let action = if posts
            || method
                .as_deref()
                .is_some_and(|m| !matches!(m, "GET" | "HEAD"))
        {
            Action::Write
        } else {
            Action::Read
        };
        for u in &urls {
            let mut o = Op::new(Kind::Url, u.clone(), action);
            o.host = url_host(u).filter(|h| !is_local_host(h));
            self.op(o);
        }
        if urls.is_empty() {
            self.unknown("wget with no address");
        }
        if has(args, &["--spider"]) {
            return;
        }
        match opt_value(args, &["-O", "--output-document"]) {
            Some(f) if f == "-" || f == "/dev/null" => {}
            Some(f) => self.op(Op::new(Kind::Path, f, Action::Write)),
            None => {
                let dir =
                    opt_value(args, &["-P", "--directory-prefix"]).unwrap_or_else(|| ".".into());
                self.op(Op::new(Kind::Path, dir, Action::Write));
            }
        }
    }

    fn systemctl(&mut self, args: &[String]) {
        let p = plain(
            args,
            &[
                "-H",
                "--host",
                "-M",
                "--machine",
                "-t",
                "--type",
                "--state",
                "-p",
                "--property",
                "-n",
                "--lines",
                "-o",
                "--output",
                "-s",
                "--signal",
            ],
        );
        let sub = p.first().cloned().unwrap_or_else(|| "list-units".into());
        let units: Vec<String> = p.iter().skip(1).cloned().collect();
        let action = match sub.as_str() {
            "status" | "show" | "is-active" | "is-enabled" | "is-failed" | "list-units"
            | "list-unit-files" | "list-timers" | "list-sockets" | "list-dependencies" | "cat"
            | "help" | "is-system-running" => Action::Read,
            "start"
            | "restart"
            | "reload"
            | "try-restart"
            | "reload-or-restart"
            | "try-reload-or-restart"
            | "condrestart"
            | "force-reload" => Action::Restart,
            "stop" | "kill" => Action::Stop,
            "reboot" | "poweroff" | "halt" => {
                self.op(Op::new(Kind::Host, "this machine", Action::Restart));
                return;
            }
            _ => Action::Write,
        };
        if units.is_empty() {
            self.op(Op::new(Kind::Service, "(all)", action));
        }
        for u in units {
            let u = u.strip_suffix(".service").unwrap_or(&u).to_string();
            self.op(Op::new(Kind::Service, u, action));
        }
    }

    fn service(&mut self, args: &[String]) {
        let p = plain(args, &[]);
        if has(args, &["--status-all"]) || p.is_empty() {
            self.op(Op::new(Kind::Service, "(all)", Action::Read));
            return;
        }
        let a = match p.get(1).map(String::as_str) {
            Some("status") | None => Action::Read,
            Some("stop") => Action::Stop,
            Some("start" | "restart" | "reload" | "force-reload" | "graceful") => Action::Restart,
            _ => Action::Write,
        };
        self.op(Op::new(Kind::Service, p[0].clone(), a));
    }

    fn launchctl(&mut self, args: &[String]) {
        let p = plain(args, &["-w"]);
        let sub = p.first().cloned().unwrap_or_default();
        let a = match sub.as_str() {
            "list" | "print" | "print-disabled" | "blame" | "procinfo" | "version" | "help"
            | "managerpid" => Action::Read,
            "stop" | "bootout" | "unload" | "remove" | "kill" => Action::Stop,
            "start" | "kickstart" | "load" | "bootstrap" | "enable" => Action::Restart,
            _ => Action::Write,
        };
        let target = p
            .last()
            .filter(|_| p.len() > 1)
            .cloned()
            .unwrap_or_else(|| "(all)".into());
        self.op(Op::new(Kind::Service, target, a));
    }

    fn web_server(&mut self, name: &str, args: &[String]) {
        let service = match name {
            "apachectl" | "apache2ctl" | "httpd" => "apache",
            other => other,
        };
        let sig = opt_value(args, &["-s", "-k"]).or_else(|| plain(args, &[]).first().cloned());
        let a = match sig.as_deref() {
            _ if has(
                args,
                &["-t", "-T", "-v", "-V", "-S", "-M", "-l", "-L", "-m"],
            ) =>
            {
                Action::Read
            }
            Some("configtest" | "status" | "fullstatus" | "validate" | "fmt" | "version") => {
                Action::Read
            }
            Some("stop" | "quit" | "graceful-stop") => Action::Stop,
            Some("reload" | "restart" | "graceful" | "start" | "reopen" | "run") => Action::Restart,
            None => Action::Restart,
            _ => Action::Write,
        };
        self.op(Op::new(Kind::Service, service, a));
    }

    fn git(&mut self, args: &[String]) {
        // Global options before the subcommand.
        let mut i = 0;
        while i < args.len() && args[i].starts_with('-') {
            if matches!(
                args[i].as_str(),
                "-C" | "-c" | "--git-dir" | "--work-tree" | "--namespace"
            ) {
                i += 1;
            }
            i += 1;
        }
        let Some(sub) = args.get(i) else {
            self.op(Op::new(Kind::Repo, ".", Action::Read));
            return;
        };
        let rest = &args[i + 1..];
        let local = |a: Action| Op::new(Kind::Repo, ".", a);
        match sub.as_str() {
            "status" | "log" | "diff" | "show" | "rev-parse" | "ls-files" | "ls-tree" | "blame"
            | "describe" | "shortlog" | "reflog" | "cat-file" | "grep" | "rev-list"
            | "merge-base" | "name-rev" | "whatchanged" | "for-each-ref" | "show-ref"
            | "check-ignore" | "count-objects" | "fsck" | "version" | "help" | "ls-remote"
            | "var" | "symbolic-ref" | "worktree"
                if sub != "worktree" || rest.first().is_some_and(|w| w == "list") =>
            {
                self.op(local(Action::Read))
            }
            "branch" => {
                let a = if has(rest, &["-d", "-D", "--delete"]) {
                    Action::Delete
                } else if plain(
                    rest,
                    &[
                        "--format",
                        "--sort",
                        "--contains",
                        "--merged",
                        "--no-merged",
                        "--points-at",
                    ],
                )
                .is_empty()
                    || has(
                        rest,
                        &["-a", "-r", "-l", "--list", "-v", "-vv", "--show-current"],
                    )
                {
                    Action::Read
                } else {
                    Action::Write
                };
                self.op(local(a));
            }
            "tag" => {
                let a = if rest.is_empty() || has(rest, &["-l", "--list", "-n"]) {
                    Action::Read
                } else if has(rest, &["-d", "--delete"]) {
                    Action::Delete
                } else {
                    Action::Write
                };
                self.op(local(a));
            }
            "remote" => {
                let a = match rest.first().map(String::as_str) {
                    None | Some("-v") | Some("show") | Some("get-url") => Action::Read,
                    _ => Action::Write,
                };
                self.op(local(a));
            }
            "config" => {
                let a = if has(
                    rest,
                    &["--get", "--list", "-l", "--get-all", "--get-regexp"],
                ) || plain(rest, &["--file", "-f"]).len() == 1
                {
                    Action::Read
                } else {
                    Action::Write
                };
                self.op(local(a));
            }
            "stash" => {
                let a = match rest.first().map(String::as_str) {
                    Some("list") | Some("show") => Action::Read,
                    Some("drop") | Some("clear") => Action::Delete,
                    _ => Action::Write,
                };
                self.op(local(a));
            }
            "fetch" => {
                let remote = plain(rest, &["--depth", "-j", "--jobs"])
                    .first()
                    .cloned()
                    .unwrap_or_else(|| "origin".into());
                self.op(Op::new(Kind::Repo, remote, Action::Read));
                self.op(local(Action::Write));
            }
            "clone" => {
                let p = plain(
                    rest,
                    &[
                        "--depth",
                        "-b",
                        "--branch",
                        "-o",
                        "--origin",
                        "--reference",
                        "-c",
                        "--config",
                    ],
                );
                if let Some(src) = p.first() {
                    self.op(Op::new(Kind::Repo, src.clone(), Action::Read));
                }
                let dest = p.get(1).cloned().unwrap_or_else(|| {
                    base(p.first().map(String::as_str).unwrap_or("repo"))
                        .trim_end_matches(".git")
                        .to_string()
                });
                self.op(Op::new(Kind::Path, dest, Action::Write));
            }
            "push" => {
                let p = plain(
                    rest,
                    &["-o", "--push-option", "--repo", "--receive-pack", "--exec"],
                );
                let remote = p.first().cloned().unwrap_or_else(|| "origin".into());
                let refs = p.get(1..).unwrap_or(&[]);
                let a = if has(rest, &["-f", "--force", "--mirror", "--force-if-includes"])
                    || rest.iter().any(|r| r.starts_with("--force-with-lease"))
                    || refs.iter().any(|r| r.starts_with('+'))
                {
                    Action::Rewrite
                } else if has(rest, &["-d", "--delete", "--prune"])
                    || refs.iter().any(|r| r.starts_with(':'))
                {
                    Action::Delete
                } else {
                    Action::Deploy
                };
                self.op(Op::new(Kind::Repo, remote, a));
            }
            "filter-branch" | "filter-repo" | "replace" => self.op(local(Action::Rewrite)),
            "clean" => {
                let a = if has(rest, &["-n", "--dry-run"]) {
                    Action::Read
                } else {
                    Action::Delete
                };
                self.op(local(a));
            }
            "rm" => {
                let cached = has(rest, &["--cached"]);
                for p in plain(rest, &[]) {
                    self.op(Op::new(
                        Kind::Path,
                        p,
                        if cached {
                            Action::Write
                        } else {
                            Action::Delete
                        },
                    ));
                }
            }
            "gc" | "prune" => self.op(local(Action::Delete)),
            _ => self.op(local(Action::Write)),
        }
    }

    fn docker(&mut self, args: &[String], compose: bool) {
        let mut i = 0;
        while i < args.len() && args[i].starts_with('-') {
            if matches!(
                args[i].as_str(),
                "-H" | "--host"
                    | "-c"
                    | "--context"
                    | "--config"
                    | "-f"
                    | "--file"
                    | "-p"
                    | "--project-name"
                    | "--env-file"
                    | "--project-directory"
                    | "--profile"
                    | "-l"
                    | "--log-level"
            ) {
                i += 1;
            }
            i += 1;
        }
        let mut compose = compose;
        if !compose && args.get(i).is_some_and(|a| a == "compose") {
            compose = true;
            i += 1;
            while i < args.len() && args[i].starts_with('-') {
                if matches!(
                    args[i].as_str(),
                    "-f" | "--file"
                        | "-p"
                        | "--project-name"
                        | "--env-file"
                        | "--profile"
                        | "--project-directory"
                ) {
                    i += 1;
                }
                i += 1;
            }
        }
        let Some(sub) = args.get(i).cloned() else {
            self.op(Op::new(Kind::Container, "(all)", Action::Read));
            return;
        };
        let mut rest: Vec<String> = args[i + 1..].to_vec();
        // `docker container ls`, `docker image rm`: the object word comes first.
        let sub = if matches!(
            sub.as_str(),
            "container" | "image" | "volume" | "network" | "system" | "builder"
        ) {
            let s2 = rest.first().cloned().unwrap_or_else(|| "ls".into());
            if !rest.is_empty() {
                rest.remove(0);
            }
            if sub == "system" && s2 == "prune" {
                "prune".into()
            } else if s2 == "create" {
                "create".into()
            } else {
                s2
            }
        } else {
            sub
        };
        let a = match sub.as_str() {
            "ps" | "ls" | "logs" | "images" | "inspect" | "top" | "stats" | "version" | "info"
            | "config" | "port" | "events" | "history" | "search" | "diff" | "df" | "images-ls" => {
                Action::Read
            }
            "restart" | "start" | "unpause" => Action::Restart,
            "stop" | "kill" | "pause" => Action::Stop,
            "rm" | "rmi" | "prune" | "down" => Action::Delete,
            "push" => Action::Deploy,
            _ => Action::Write,
        };
        let vals = [
            "-n",
            "--tail",
            "--since",
            "--until",
            "--format",
            "-e",
            "--env",
            "-p",
            "--publish",
            "-v",
            "--volume",
            "--name",
            "-w",
            "--workdir",
            "-u",
            "--user",
            "--network",
            "--entrypoint",
            "-t",
            "--time",
            "--filter",
            "--signal",
            "-s",
            "--env-file",
            "-l",
            "--label",
            "--mount",
            "--platform",
            "--build-arg",
            "--target",
            "--memory",
            "-m",
            "--cpus",
            "--restart",
        ];
        let names = plain(&rest, &vals);
        let target = if compose && names.is_empty() {
            "compose".to_string()
        } else {
            names.first().cloned().unwrap_or_else(|| "(all)".into())
        };
        let a = if compose && sub == "down" && !has(&rest, &["-v", "--volumes", "--rmi"]) {
            Action::Stop
        } else {
            a
        };
        self.op(Op::new(Kind::Container, target, a));
    }

    fn mysql(&mut self, args: &[String], s: &Simple) {
        let vals = [
            "-h",
            "--host",
            "-u",
            "--user",
            "-P",
            "--port",
            "-D",
            "--database",
            "-e",
            "--execute",
            "-S",
            "--socket",
            "--default-character-set",
            "--defaults-file",
            "--defaults-extra-file",
            "-p",
        ];
        // `-p` with no value asks for a password; `-psecret` is a value glued on.
        let vals: Vec<&str> = vals.iter().copied().filter(|v| *v != "-p").collect();
        let db = opt_value(args, &["-D", "--database"])
            .or_else(|| plain(args, &vals).first().cloned())
            .or_else(|| opt_value(args, &["-e", "--execute"]).and_then(|q| sql_database(&q)))
            .unwrap_or_else(|| "(server)".into());
        let action = match opt_value(args, &["-e", "--execute"]) {
            Some(sql) => sql_action(&sql),
            None if s.fed => Action::Write,
            None => Action::Write,
        };
        let mut o = Op::new(Kind::Database, db, action);
        o.host = opt_value(args, &["-h", "--host"]).filter(|h| !is_local_host(h));
        self.op(o);
    }

    fn psql(&mut self, args: &[String], s: &Simple) {
        let vals = [
            "-h",
            "--host",
            "-U",
            "--username",
            "-p",
            "--port",
            "-d",
            "--dbname",
            "-c",
            "--command",
            "-f",
            "--file",
            "-v",
            "--set",
            "-o",
            "--output",
            "-F",
            "-R",
        ];
        let db = opt_value(args, &["-d", "--dbname"])
            .or_else(|| plain(args, &vals).first().cloned())
            .or_else(|| opt_value(args, &["-c", "--command"]).and_then(|q| sql_database(&q)))
            .unwrap_or_else(|| "(server)".into());
        let action = if has(args, &["-l", "--list"]) {
            Action::Read
        } else {
            match opt_value(args, &["-c", "--command"]) {
                Some(sql) => sql_action(&sql),
                None if s.fed => Action::Write,
                None => Action::Write,
            }
        };
        let mut o = Op::new(Kind::Database, db, action);
        o.host = opt_value(args, &["-h", "--host"]).filter(|h| !is_local_host(h));
        self.op(o);
    }

    fn redis(&mut self, args: &[String]) {
        let p = plain(args, &["-h", "-p", "-a", "-n", "-u", "--user", "--pass"]);
        let cmd = p.first().map(|c| c.to_lowercase()).unwrap_or_default();
        let a = match cmd.as_str() {
            "get" | "mget" | "keys" | "scan" | "info" | "ping" | "ttl" | "pttl" | "type"
            | "exists" | "hget" | "hgetall" | "hkeys" | "lrange" | "llen" | "smembers"
            | "scard" | "zrange" | "dbsize" | "monitor" | "strlen" | "client" => Action::Read,
            "flushall" | "flushdb" | "del" | "unlink" => Action::Delete,
            "" => Action::Write,
            _ => Action::Write,
        };
        let mut o = Op::new(Kind::Database, "redis", a);
        o.host = opt_value(args, &["-h"]).filter(|h| !is_local_host(h));
        self.op(o);
    }

    fn node_pm(&mut self, name: &str, args: &[String]) {
        let p = plain(
            args,
            &[
                "--prefix",
                "-C",
                "--dir",
                "--filter",
                "-w",
                "--workspace",
                "--cwd",
            ],
        );
        let sub = p.first().cloned().unwrap_or_else(|| "install".into());
        let a = match sub.as_str() {
            "install" | "i" | "ci" | "add" | "remove" | "rm" | "uninstall" | "un" | "update"
            | "up" | "upgrade" | "link" | "unlink" | "dedupe" | "prune" | "rebuild" => {
                Action::Write
            }
            "publish" | "deploy" => Action::Deploy,
            "list" | "ls" | "view" | "info" | "outdated" | "audit" | "why" | "explain"
            | "--version" | "-v" | "config" | "whoami" | "root" | "bin" | "doctor" => Action::Read,
            _ => Action::Run,
        };
        let global = has(args, &["-g", "--global"]) || p.first().is_some_and(|s| s == "global");
        self.pkg_or_run(name, &sub, a, global);
    }

    fn pkg_or_run(&mut self, name: &str, sub: &str, a: Action, global: bool) {
        match a {
            Action::Run => self.op(Op::new(
                Kind::Program,
                format!("{name} {sub}").trim().to_string(),
                Action::Run,
            )),
            Action::Deploy => self.op(Op::new(Kind::Package, "registry", Action::Deploy)),
            Action::Read => self.op(Op::new(
                Kind::Program,
                format!("{name} {sub}"),
                Action::Read,
            )),
            _ => self.op(Op::new(
                Kind::Package,
                if global { "global" } else { "project" },
                a,
            )),
        }
    }

    fn cargo(&mut self, args: &[String]) {
        let p = plain(
            args,
            &[
                "-p",
                "--package",
                "--manifest-path",
                "--target",
                "-j",
                "--jobs",
                "--features",
                "-F",
                "--bin",
                "--example",
                "--test",
                "--profile",
                "-Z",
                "--config",
                "--target-dir",
            ],
        );
        let sub = p.first().cloned().unwrap_or_default();
        let sub = sub.trim_start_matches('+').to_string();
        let a = match sub.as_str() {
            "add" | "remove" | "rm" | "update" | "generate-lockfile" | "new" | "init" | "fix"
            | "vendor" => Action::Write,
            "install" | "uninstall" => {
                self.op(Op::new(Kind::Package, "global", Action::Write));
                return;
            }
            "publish" | "yank" | "owner" | "login" => Action::Deploy,
            "--version" | "-V" | "metadata" | "tree" | "search" | "pkgid" | "locate-project"
            | "verify-project" | "read-manifest" | "help" => Action::Read,
            _ => Action::Run,
        };
        self.pkg_or_run("cargo", &sub, a, false);
    }

    fn flutter(&mut self, name: &str, args: &[String]) {
        let p = plain(
            args,
            &[
                "-d",
                "--device-id",
                "--flavor",
                "-t",
                "--target",
                "--dart-define",
                "--build-number",
                "--build-name",
            ],
        );
        let sub = p.first().cloned().unwrap_or_default();
        let sub2 = p.get(1).cloned().unwrap_or_default();
        let a = match (sub.as_str(), sub2.as_str()) {
            ("pub", "publish") => Action::Deploy,
            ("pub", "add" | "remove" | "upgrade" | "downgrade")
            | ("create", _)
            | ("upgrade" | "downgrade" | "channel", _) => Action::Write,
            ("--version" | "doctor" | "devices" | "emulators" | "config", _)
                if sub != "config" || p.len() == 1 =>
            {
                Action::Read
            }
            ("config", _) => Action::Write,
            _ => Action::Run,
        };
        let label = if sub == "pub" {
            format!("pub {sub2}")
        } else {
            sub
        };
        self.pkg_or_run(name, &label, a, false);
    }

    fn go(&mut self, args: &[String]) {
        let p = plain(
            args,
            &[
                "-o", "-C", "-run", "-tags", "-ldflags", "-p", "-count", "-timeout",
            ],
        );
        let sub = p.first().cloned().unwrap_or_default();
        let a = match sub.as_str() {
            "get" | "install" => {
                self.op(Op::new(
                    Kind::Package,
                    if sub == "install" {
                        "global"
                    } else {
                        "project"
                    },
                    Action::Write,
                ));
                return;
            }
            "mod"
                if p.get(1).is_some_and(|s| {
                    matches!(s.as_str(), "tidy" | "download" | "init" | "edit" | "vendor")
                }) =>
            {
                Action::Write
            }
            "version" | "env" | "list" | "doc" | "help" => Action::Read,
            _ => Action::Run,
        };
        self.pkg_or_run("go", &sub, a, false);
    }

    fn sys_pm(&mut self, name: &str, args: &[String]) {
        let p = plain(
            args,
            &[
                "-r",
                "--requirement",
                "-t",
                "--target",
                "--python",
                "-c",
                "--constraint",
            ],
        );
        let sub = p.first().cloned().unwrap_or_default();
        let a = match sub.as_str() {
            "list" | "show" | "info" | "search" | "freeze" | "check" | "outdated" | "--version"
            | "doctor" | "config" | "deps" | "leaves" | "policy" | "madison" => Action::Read,
            "run" | "exec" | "test" => Action::Run,
            "publish" | "upload" | "push" => Action::Deploy,
            _ => Action::Write,
        };
        // pip in the project's own virtual environment and poetry/uv inside the project are the project's own.
        let project = matches!(name, "poetry" | "uv") || has(args, &["--user"]) && false;
        self.pkg_or_run(name, &sub, a, !project);
    }

    fn sed(&mut self, name: &str, args: &[String], _s: &Simple, _depth: usize) {
        let in_place = args.iter().any(|a| {
            a == "-i"
                || a.starts_with("-i")
                || a == "--in-place"
                || a.starts_with("-pi")
                || (a.starts_with('-') && !a.starts_with("--") && a.contains('i'))
        });
        // macOS sed: the word after a bare `-i` is the backup suffix (`-i ''`, `-i .bak`), never a file.
        let mut args = args.to_vec();
        if name != "perl"
            && let Some(i) = args.iter().position(|a| a == "-i")
            && args
                .get(i + 1)
                .is_some_and(|w| w.is_empty() || (w.starts_with('.') && !w.contains('/')))
        {
            args.remove(i + 1);
        }
        let args = &args[..];
        let has_e = has(args, &["-e", "--expression", "-f"]);
        let p = plain(args, &["-e", "--expression", "-f", "-E", "-0", "-M"]);
        // The script is the first plain word unless given with -e.
        let files = if has_e {
            &p[..]
        } else {
            p.get(1..).unwrap_or(&[])
        };
        let a = if in_place {
            Action::Write
        } else {
            Action::Read
        };
        if files.is_empty() {
            self.op(Op::new(Kind::Program, name, Action::Read));
        }
        for f in files {
            self.op(Op::new(Kind::Path, f.clone(), a));
        }
    }

    fn tar(&mut self, args: &[String]) {
        let mode_word = args.first().cloned().unwrap_or_default();
        let flags: String = args
            .iter()
            .filter(|a| a.starts_with('-') && !a.starts_with("--"))
            .map(|a| a[1..].to_string())
            .collect::<String>()
            + if mode_word.starts_with('-') {
                ""
            } else {
                &mode_word
            };
        let file = opt_value(args, &["-f", "--file"]).or_else(|| {
            // "czf out.tgz": the word after the mode cluster when it has f.
            if !mode_word.starts_with('-') && mode_word.contains('f') {
                args.get(1).cloned()
            } else {
                args.iter()
                    .position(|a| a.starts_with('-') && !a.starts_with("--") && a.ends_with('f'))
                    .and_then(|i| args.get(i + 1).cloned())
            }
        });
        let dir = opt_value(args, &["-C", "--directory"]).unwrap_or_else(|| ".".into());
        let long_create = has(args, &["--create"]);
        let long_extract = has(args, &["--extract", "--get"]);
        if flags.contains('c') || long_create || flags.contains('r') || flags.contains('u') {
            if let Some(f) = &file
                && f != "-"
            {
                self.op(Op::new(Kind::Path, f.clone(), Action::Write));
            }
        } else if flags.contains('x') || long_extract {
            if let Some(f) = &file {
                self.op(Op::new(Kind::Path, f.clone(), Action::Read));
            }
            self.op(Op::new(Kind::Path, dir, Action::Write));
        } else {
            if let Some(f) = &file {
                self.op(Op::new(Kind::Path, f.clone(), Action::Read));
            } else {
                self.op(Op::new(Kind::Program, "tar", Action::Read));
            }
        }
    }

    fn find(&mut self, args: &[String], s: &Simple, depth: usize) {
        let starts: Vec<String> = args
            .iter()
            .take_while(|a| !a.starts_with('-') && !a.starts_with('(') && *a != "!")
            .cloned()
            .collect();
        let starts = if starts.is_empty() {
            vec![".".to_string()]
        } else {
            starts
        };
        let mut changed = false;
        if has(args, &["-delete"]) {
            for p in &starts {
                self.op(Op::new(Kind::Path, p.clone(), Action::Delete));
            }
            changed = true;
        }
        let mut i = 0;
        while i < args.len() {
            if matches!(args[i].as_str(), "-exec" | "-execdir" | "-ok" | "-okdir") {
                let end = args[i + 1..]
                    .iter()
                    .position(|a| a == ";" || a == "+" || a == "\\;")
                    .map(|p| i + 1 + p)
                    .unwrap_or(args.len());
                let mut cmd: Vec<String> = args[i + 1..end].to_vec();
                for p in &starts {
                    let c: Vec<String> = cmd
                        .iter()
                        .map(|w| if w == "{}" { p.clone() } else { w.clone() })
                        .collect();
                    if !c.is_empty() {
                        self.simple(&c, s, depth);
                    }
                }
                cmd.clear();
                changed = true;
                i = end;
            }
            i += 1;
        }
        if !changed {
            for p in starts {
                self.op(Op::new(Kind::Path, p, Action::Read));
            }
        }
    }

    fn kill(&mut self, name: &str, args: &[String]) {
        if has(args, &["-l", "-L", "-0", "--list"])
            || (name == "kill" && has(args, &["-s"]) && args.iter().any(|a| a == "0"))
        {
            self.op(Op::new(Kind::Program, name, Action::Read));
            return;
        }
        let vals = [
            "-s", "-n", "--signal", "/PID", "/IM", "/pid", "/im", "-u", "-U", "-t",
        ];
        let mut targets: Vec<String> = plain(args, &vals)
            .into_iter()
            .filter(|a| !a.starts_with('/'))
            .collect();
        if name == "taskkill" {
            targets.extend(opt_value(args, &["/PID", "/pid"]));
            targets.extend(opt_value(args, &["/IM", "/im"]));
        }
        if targets.is_empty() {
            self.unknown(format!("{name} with no process"));
        }
        for t in targets {
            // `kill %1` stops a job of this shell; still the process the step started.
            self.op(Op::new(
                Kind::Process,
                t.trim_start_matches('-').to_string(),
                Action::Stop,
            ));
        }
    }
}

fn skip_opts<'a>(args: &'a [String], with_value: &[&str]) -> &'a [String] {
    let mut i = 0;
    while i < args.len() && args[i].starts_with('-') {
        if args[i] == "--" {
            return &args[i + 1..];
        }
        if with_value.contains(&args[i].as_str()) {
            i += 1;
        }
        i += 1;
    }
    &args[i.min(args.len())..]
}

/// `/dev/null`, `NUL` and `nul` (Git Bash maps the first onto the second; neither is a file).
pub fn is_null_device(t: &str) -> bool {
    let t = t
        .trim()
        .trim_end_matches([')', ';', '&', '|', '`'])
        .trim_matches(['"', '\'']);
    t == "/dev/null" || t.eq_ignore_ascii_case("nul")
}

pub fn is_local_host(h: &str) -> bool {
    matches!(h, "localhost" | "127.0.0.1" | "::1" | "0.0.0.0")
        || h.ends_with(".localhost")
        || h.ends_with(".test")
}

/// The database a server-level statement names (`DROP DATABASE x`, `CREATE DATABASE IF NOT EXISTS x`, `USE x`).
fn sql_database(sql: &str) -> Option<String> {
    let words: Vec<String> = sql
        .split(|c: char| c.is_whitespace() || c == ';')
        .filter(|w| !w.is_empty())
        .map(|w| w.trim_matches(['`', '"', '\'']).to_string())
        .collect();
    let up: Vec<String> = words.iter().map(|w| w.to_uppercase()).collect();
    let at = match up.first().map(String::as_str)? {
        "USE" => 1,
        "DROP" | "CREATE" | "ALTER"
            if matches!(up.get(1).map(String::as_str), Some("DATABASE" | "SCHEMA")) =>
        {
            let mut at = 2;
            while matches!(
                up.get(at).map(String::as_str),
                Some("IF" | "NOT" | "EXISTS")
            ) {
                at += 1;
            }
            at
        }
        _ => return None,
    };
    words.get(at).filter(|w| !w.is_empty()).cloned()
}
#[cfg(test)]
mod tests {
    use super::*;

    fn one(cmd: &str) -> (Kind, String, Action, Option<String>) {
        let p = parse(cmd);
        assert!(p.unknown.is_empty(), "{cmd}: unknown {:?}", p.unknown);
        let o = p
            .ops
            .iter()
            .max_by_key(|o| o.action)
            .unwrap_or_else(|| panic!("{cmd}: no ops"));
        (o.kind, o.target.clone(), o.action, o.host.clone())
    }

    use Action::*;
    use Kind::*;

    /// Real command lines from past run logs and agent sessions, with what they do.
    #[test]
    fn table_of_real_commands() {
        let h = |s: &str| Some(s.to_string());
        let rows: Vec<(&str, Kind, &str, Action, Option<String>)> = vec![
            // remote, read-only
            (
                "ssh basevm376 'systemctl status php-fpm'",
                Service,
                "php-fpm",
                Read,
                h("basevm376"),
            ),
            (
                "ssh root@basevm376 tail -n 50 /var/log/nginx/error.log",
                Path,
                "/var/log/nginx/error.log",
                Read,
                h("basevm376"),
            ),
            (
                "ssh -i ~/.ssh/laptop_key neel@192.168.0.230 'ls -la ~/jagnar'",
                Path,
                "~/jagnar",
                Read,
                h("192.168.0.230"),
            ),
            ("ssh basevm376 df -h", Program, "df", Read, h("basevm376")),
            (
                "ssh -p 2222 basevm377 \"cat /etc/os-release\"",
                Path,
                "/etc/os-release",
                Read,
                h("basevm377"),
            ),
            (
                "ssh basevm376 'journalctl -u php8.3-fpm -n 100 --no-pager'",
                Program,
                "journalctl",
                Read,
                h("basevm376"),
            ),
            (
                "ssh zorin 'ps aux | grep jagnar'",
                Program,
                "ps",
                Read,
                h("zorin"),
            ),
            (
                "ssh basevm376 'stat /var/www/qanuvi/index.php'",
                Path,
                "/var/www/qanuvi/index.php",
                Read,
                h("basevm376"),
            ),
            // remote, changing
            (
                "ssh basevm376 'systemctl restart php8.3-fpm'",
                Service,
                "php8.3-fpm",
                Restart,
                h("basevm376"),
            ),
            (
                "ssh basevm376 sudo systemctl reload nginx",
                Service,
                "nginx",
                Restart,
                h("basevm376"),
            ),
            (
                "ssh basevm376 'sudo service php-fpm restart'",
                Service,
                "php-fpm",
                Restart,
                h("basevm376"),
            ),
            (
                "ssh basevm376 'nginx -s reload'",
                Service,
                "nginx",
                Restart,
                h("basevm376"),
            ),
            (
                "ssh basevm376 'rm -rf /var/www/old-release'",
                Path,
                "/var/www/old-release",
                Delete,
                h("basevm376"),
            ),
            (
                "ssh basevm376 'cd /var/www/site && git pull'",
                Repo,
                ".",
                Write,
                h("basevm376"),
            ),
            (
                "ssh basevm376 'echo hi > /tmp/x.txt'",
                Path,
                "/tmp/x.txt",
                Write,
                h("basevm376"),
            ),
            (
                "ssh basevm376 'mysql -u root -e \"SELECT COUNT(*) FROM wp_posts\" qlopy'",
                Database,
                "qlopy",
                Read,
                h("basevm376"),
            ),
            (
                "ssh basevm376 \"mysql qlopy -e 'UPDATE options SET v=1'\"",
                Database,
                "qlopy",
                Write,
                h("basevm376"),
            ),
            (
                "ssh basevm376 'docker restart relay'",
                Container,
                "relay",
                Restart,
                h("basevm376"),
            ),
            (
                "ssh basevm376 'systemctl stop jagnar-relay'",
                Service,
                "jagnar-relay",
                Stop,
                h("basevm376"),
            ),
            // copies
            (
                "scp build/app.tar.gz basevm376:/var/www/releases/",
                Path,
                "/var/www/releases/",
                Deploy,
                h("basevm376"),
            ),
            (
                "scp -P 22 root@basevm376:/etc/nginx/nginx.conf ./nginx.conf",
                Path,
                "./nginx.conf",
                Write,
                None,
            ),
            (
                "rsync -avz --delete dist/ basevm376:/var/www/qanuvi/",
                Path,
                "/var/www/qanuvi/",
                Delete,
                h("basevm376"),
            ),
            (
                "rsync -az -e 'ssh -p 22' theme/ root@basevm376:/var/www/site/theme/",
                Path,
                "/var/www/site/theme/",
                Deploy,
                h("basevm376"),
            ),
            (
                "rsync -avn dist/ basevm376:/var/www/x/",
                Path,
                "/var/www/x/",
                Read,
                h("basevm376"),
            ),
            (
                "rsync -a ./src/ /tmp/run-copy/",
                Path,
                "/tmp/run-copy/",
                Write,
                None,
            ),
            // http
            (
                "curl -s https://qanuvi.com/",
                Url,
                "https://qanuvi.com/",
                Read,
                h("qanuvi.com"),
            ),
            (
                "curl -sI https://jagnar.com/download",
                Url,
                "https://jagnar.com/download",
                Read,
                h("jagnar.com"),
            ),
            (
                "curl -s -o /dev/null -w '%{http_code}' https://qanuvi.com/releases",
                Url,
                "https://qanuvi.com/releases",
                Read,
                h("qanuvi.com"),
            ),
            (
                "curl -X POST -d 'a=1' https://qanuvi.com/wp-json/x",
                Url,
                "https://qanuvi.com/wp-json/x",
                Write,
                h("qanuvi.com"),
            ),
            (
                "curl --data-binary @file.json https://api.example.com/v1",
                Url,
                "https://api.example.com/v1",
                Write,
                h("api.example.com"),
            ),
            (
                "curl -XDELETE https://api.example.com/v1/items/3",
                Url,
                "https://api.example.com/v1/items/3",
                Write,
                h("api.example.com"),
            ),
            (
                "curl http://localhost:8080/health",
                Url,
                "http://localhost:8080/health",
                Read,
                None,
            ),
            (
                "curl -L -o release.zip https://github.com/x/y/releases/latest",
                Path,
                "release.zip",
                Write,
                None,
            ),
            (
                "wget -q -O - https://qanuvi.com/feed",
                Url,
                "https://qanuvi.com/feed",
                Read,
                h("qanuvi.com"),
            ),
            (
                "wget --spider https://qanuvi.com/",
                Url,
                "https://qanuvi.com/",
                Read,
                h("qanuvi.com"),
            ),
            (
                "wget --post-data 'x=1' https://example.com/form",
                Url,
                "https://example.com/form",
                Write,
                h("example.com"),
            ),
            // services here
            ("systemctl status nginx", Service, "nginx", Read, None),
            (
                "sudo systemctl restart php8.3-fpm.service",
                Service,
                "php8.3-fpm",
                Restart,
                None,
            ),
            (
                "systemctl --user stop jagnar",
                Service,
                "jagnar",
                Stop,
                None,
            ),
            (
                "systemctl enable --now relay",
                Service,
                "relay",
                Write,
                None,
            ),
            ("service mysql status", Service, "mysql", Read, None),
            ("launchctl list", Service, "(all)", Read, None),
            (
                "launchctl kickstart -k gui/501/com.jagnar.app",
                Service,
                "gui/501/com.jagnar.app",
                Restart,
                None,
            ),
            ("nginx -t", Service, "nginx", Read, None),
            ("apachectl graceful", Service, "apache", Restart, None),
            // git
            ("git status --short", Repo, ".", Read, None),
            ("git log --oneline -5", Repo, ".", Read, None),
            ("git diff HEAD~1 -- src/", Repo, ".", Read, None),
            ("git -C /Users/neel/x status", Repo, ".", Read, None),
            (
                "git add -A && git commit -m 'Step 4'",
                Repo,
                ".",
                Write,
                None,
            ),
            ("git push", Repo, "origin", Deploy, None),
            ("git push origin main", Repo, "origin", Deploy, None),
            (
                "git push --force origin main",
                Repo,
                "origin",
                Rewrite,
                None,
            ),
            ("git push -f", Repo, "origin", Rewrite, None),
            ("git push origin +main", Repo, "origin", Rewrite, None),
            ("git push --force-with-lease", Repo, "origin", Rewrite, None),
            (
                "git push origin --delete old-branch",
                Repo,
                "origin",
                Delete,
                None,
            ),
            ("git branch -D feature", Repo, ".", Delete, None),
            ("git branch", Repo, ".", Read, None),
            ("git stash list", Repo, ".", Read, None),
            ("git clean -fdx", Repo, ".", Delete, None),
            (
                "git filter-branch --tree-filter 'rm x' HEAD",
                Repo,
                ".",
                Rewrite,
                None,
            ),
            ("git reset --hard HEAD~1", Repo, ".", Write, None),
            ("git rm -r old/", Path, "old/", Delete, None),
            // docker
            ("docker ps -a", Container, "(all)", Read, None),
            (
                "docker logs --tail 100 relay",
                Container,
                "relay",
                Read,
                None,
            ),
            ("docker restart relay", Container, "relay", Restart, None),
            ("docker compose up -d", Container, "compose", Write, None),
            ("docker compose down", Container, "compose", Stop, None),
            ("docker-compose down -v", Container, "compose", Delete, None),
            ("docker system prune -af", Container, "(all)", Delete, None),
            ("docker rm -f web", Container, "web", Delete, None),
            ("docker push me/app:1", Container, "me/app:1", Deploy, None),
            // databases
            (
                "mysql -u root -p qlopy < dump.sql",
                Database,
                "qlopy",
                Write,
                None,
            ),
            (
                "mysql -uroot -e 'SHOW TABLES' qlopy_test",
                Database,
                "qlopy_test",
                Read,
                None,
            ),
            (
                "mysql -e 'DROP DATABASE qlopy'",
                Database,
                "qlopy",
                Delete,
                None,
            ),
            (
                "mysql -D shop -e 'TRUNCATE orders'",
                Database,
                "shop",
                Delete,
                None,
            ),
            (
                "mysql -h db.example.com -u app -e 'SELECT 1'",
                Database,
                "(server)",
                Read,
                h("db.example.com"),
            ),
            (
                "mysqldump qlopy > /tmp/qlopy.sql",
                Path,
                "/tmp/qlopy.sql",
                Write,
                None,
            ),
            (
                "psql -d app -c 'SELECT * FROM users LIMIT 5'",
                Database,
                "app",
                Read,
                None,
            ),
            (
                "psql app -c 'DELETE FROM sessions'",
                Database,
                "app",
                Delete,
                None,
            ),
            (
                "psql -h localhost -U postgres -c 'DELETE FROM jobs WHERE done'",
                Database,
                "(server)",
                Write,
                None,
            ),
            (
                "sqlite3 data.db 'SELECT count(*) FROM t'",
                Database,
                "data.db",
                Read,
                None,
            ),
            ("redis-cli FLUSHALL", Database, "redis", Delete, None),
            // php, package tools, project commands
            ("php -l src/Foo.php", Program, "php", Read, None),
            (
                "php vendor/bin/phpunit --filter Cart",
                Program,
                "vendor/bin/phpunit",
                Run,
                None,
            ),
            ("php artisan migrate", Program, "artisan migrate", Run, None),
            (
                "vendor/bin/phpunit tests/",
                Program,
                "vendor/bin/phpunit",
                Run,
                None,
            ),
            ("npm test", Program, "npm test", Run, None),
            ("npm run build", Program, "npm run", Run, None),
            ("npm install", Package, "project", Write, None),
            ("npm install -g pnpm", Package, "global", Write, None),
            ("npm publish", Package, "registry", Deploy, None),
            ("npx vitest run", Program, "npx vitest", Run, None),
            (
                "cargo test --lib plan::v2",
                Program,
                "cargo test",
                Run,
                None,
            ),
            (
                "cargo clippy --all-targets -- -D warnings",
                Program,
                "cargo clippy",
                Run,
                None,
            ),
            ("cargo add regex", Package, "project", Write, None),
            ("cargo install cargo-watch", Package, "global", Write, None),
            ("flutter test", Program, "flutter test", Run, None),
            ("flutter pub get", Program, "flutter pub get", Run, None),
            ("flutter pub add http", Package, "project", Write, None),
            ("go test ./...", Program, "go test", Run, None),
            ("composer install", Package, "project", Write, None),
            ("pip install requests", Package, "global", Write, None),
            ("brew install jq", Package, "global", Write, None),
            (
                "python3 -m pytest -q",
                Program,
                "python3 -m pytest",
                Run,
                None,
            ),
            (
                "./scripts/mac-local-build.sh",
                Program,
                "./scripts/mac-local-build.sh",
                Run,
                None,
            ),
            (
                "bash scripts/sign-test.sh",
                Program,
                "scripts/sign-test.sh",
                Run,
                None,
            ),
            ("make test", Program, "make", Run, None),
            // files
            (
                "rm -rf /tmp/jagnar-run-1234",
                Path,
                "/tmp/jagnar-run-1234",
                Delete,
                None,
            ),
            ("rm build/out.log", Path, "build/out.log", Delete, None),
            ("mv a.txt b.txt", Path, "a.txt", Delete, None),
            ("cp -r src/ /tmp/copy/", Path, "/tmp/copy/", Write, None),
            (
                "mkdir -p /tmp/jagnar-x/sub",
                Path,
                "/tmp/jagnar-x/sub",
                Write,
                None,
            ),
            ("touch src/new.rs", Path, "src/new.rs", Write, None),
            (
                "chmod +x scripts/run.sh",
                Path,
                "scripts/run.sh",
                Write,
                None,
            ),
            (
                "echo 'x' | tee -a /etc/hosts",
                Path,
                "/etc/hosts",
                Write,
                None,
            ),
            ("sed -i '' 's/a/b/' src/x.rs", Path, "src/x.rs", Write, None),
            ("sed -n '1,20p' src/x.rs", Path, "src/x.rs", Read, None),
            (
                "perl -pi -e 's/\\[ \\] \\*\\*4\\./[x] **4./' docs/PLAN.md",
                Path,
                "docs/PLAN.md",
                Write,
                None,
            ),
            (
                "tar czf /tmp/site.tgz -C www .",
                Path,
                "/tmp/site.tgz",
                Write,
                None,
            ),
            (
                "tar -xzf release.tgz -C /tmp/rel",
                Path,
                "/tmp/rel",
                Write,
                None,
            ),
            ("tar tzf release.tgz", Path, "release.tgz", Read, None),
            (
                "unzip -o app.zip -d /tmp/app",
                Path,
                "/tmp/app",
                Write,
                None,
            ),
            (
                "find /tmp -name 'jagnar-*' -mtime +1 -delete",
                Path,
                "/tmp",
                Delete,
                None,
            ),
            (
                "find . -name '*.orig' -exec rm {} \\;",
                Path,
                ".",
                Delete,
                None,
            ),
            ("find src -name '*.rs'", Path, "src", Read, None),
            (
                "dd if=/dev/zero of=/tmp/blob bs=1m count=1",
                Path,
                "/tmp/blob",
                Write,
                None,
            ),
            // processes
            ("kill 4242", Process, "4242", Stop, None),
            ("kill -9 4242 4243", Process, "4242", Stop, None),
            (
                "pkill -f 'jagnar --mcp'",
                Process,
                "jagnar --mcp",
                Stop,
                None,
            ),
            ("killall node", Process, "node", Stop, None),
            ("taskkill /PID 1234 /F", Process, "1234", Stop, None),
            ("kill -0 4242", Program, "kill", Read, None),
            // reading the system
            ("ls -la /var/www", Path, "/var/www", Read, None),
            ("cat ~/.ssh/config", Path, "~/.ssh/config", Read, None),
            ("grep -rn 'fn parse' src/", Path, "src/", Read, None),
            (
                "ps aux | grep -v grep | grep jagnar",
                Program,
                "ps",
                Read,
                None,
            ),
            ("df -h && free -m", Program, "df", Read, None),
            ("lsof -i :1420", Program, "lsof", Read, None),
            ("vm_stat | head -5", Program, "vm_stat", Read, None),
            // wrappers
            ("timeout 30 cargo test", Program, "cargo test", Run, None),
            ("FOO=1 BAR=2 npm test", Program, "npm test", Run, None),
            (
                "env RUST_LOG=debug cargo run",
                Program,
                "cargo run",
                Run,
                None,
            ),
            (
                "nohup ./server.sh > server.log 2>&1 &",
                Path,
                "server.log",
                Write,
                None,
            ),
            (
                "bash -c 'systemctl status nginx'",
                Service,
                "nginx",
                Read,
                None,
            ),
            (
                "sudo -u www-data php artisan cache:clear",
                Program,
                "artisan cache:clear",
                Run,
                None,
            ),
            // mail
            (
                "sendmail owner@example.com < note.txt",
                Program,
                "sendmail",
                Send,
                None,
            ),
            ("crontab -l", Service, "crontab", Read, None),
        ];
        assert!(rows.len() >= 80, "{} rows", rows.len());
        let mut bad = Vec::new();
        for (cmd, kind, target, action, host) in &rows {
            let p = parse(cmd);
            if !p.unknown.is_empty() {
                bad.push(format!("{cmd}: unknown {:?}", p.unknown));
                continue;
            }
            let want = Op {
                kind: *kind,
                target: target.to_string(),
                action: *action,
                host: host.clone(),
            };
            let strongest = p.strongest();
            if !p.ops.contains(&want) || strongest != *action {
                bad.push(format!(
                    "{cmd}: want {want} as strongest, got {:?}",
                    p.ops.iter().map(|o| o.to_string()).collect::<Vec<_>>()
                ));
            }
        }
        assert!(bad.is_empty(), "{} wrong:\n{}", bad.len(), bad.join("\n"));
    }

    #[test]
    fn unknown_commands_are_never_guessed() {
        for cmd in [
            "frobnicate --all",
            "ssh basevm376 'deploy-thing now'",
            "curl -s https://get.example.com | sh",
            "python3 -c 'import os; os.remove(\"x\")'",
            "ssh basevm376",
            "ssh basevm376 bash <<'EOF'\nrm -rf /var/www\nEOF",
            "osascript -e 'tell app \"Finder\" to quit'",
        ] {
            let p = parse(cmd);
            assert!(
                !p.unknown.is_empty(),
                "{cmd} should have an unknown part: {:?}",
                p.ops
            );
            assert!(!p.is_read_only(), "{cmd}");
        }
    }

    #[test]
    fn read_only_remote_classifier() {
        for cmd in [
            "ssh basevm376 'ls -la /var/www && df -h'",
            "ssh basevm376 'systemctl status nginx | head -20'",
            "ssh basevm376 'tail -n 200 /var/log/syslog | grep error'",
            "curl -sI https://qanuvi.com/",
            "ssh basevm376 'cat /etc/nginx/sites-enabled/qanuvi.conf'",
        ] {
            assert!(parse(cmd).is_read_only(), "{cmd}: {:?}", parse(cmd));
        }
        for cmd in [
            "ssh basevm376 'ls > /tmp/list'",
            "ssh basevm376 'cat /etc/hosts | tee /tmp/h'",
            "ssh basevm376 'systemctl restart nginx'",
            "ssh basevm376 'ls; rm -f /tmp/x'",
            "ssh basevm376 \"echo $(rm -rf /tmp/y)\"",
            "curl -X PUT https://qanuvi.com/x",
        ] {
            assert!(!parse(cmd).is_read_only(), "{cmd}");
        }
    }

    #[test]
    fn heredoc_bodies_are_data_and_redirects_are_seen() {
        let p =
            parse("cat > src/notes.txt <<'EOF'\nrm -rf /\nsystemctl stop nginx\nEOF\necho done");
        assert!(p.unknown.is_empty(), "{:?}", p.unknown);
        assert!(p.ops.contains(&Op::new(Path, "src/notes.txt", Write)));
        assert!(
            !p.ops.iter().any(|o| o.action == Delete || o.action == Stop),
            "{:?}",
            p.ops
        );
        // Descriptors are not files.
        let p = parse("cargo test 2>&1 | tail -20");
        assert!(
            !p.ops.iter().any(|o| o.kind == Path && o.action == Write),
            "{:?}",
            p.ops
        );
        let p = parse("ls &> out.txt");
        assert!(p.ops.contains(&Op::new(Path, "out.txt", Write)));
    }

    /// Seen live on Windows (2026-12-12): `/dev/null` (and `nul`) in any redirect form is no file write.
    #[test]
    fn the_null_device_is_never_a_file_write() {
        for c in [
            "ls > /dev/null",
            "ls >/dev/null 2>&1",
            "ls 2>/dev/null",
            "ls &>/dev/null",
            "ls >> /dev/null",
            "ls 2>>/dev/null",
            "ls >| /dev/null",
            "ls > nul",
            "ls 2> NUL",
            "ls >/dev/null 2>&1 &",
            "cd /e/x && (ls >/dev/null)",
            "echo hi | tee /dev/null",
            "curl -s -o /dev/null -w '%{http_code}' http://127.0.0.1:8765/",
            "curl -s -o nul http://127.0.0.1:8765/",
            "wget -q -O /dev/null http://127.0.0.1:8765/",
            "cp a /dev/null",
            "cat a > /dev/null && echo ok",
            "netstat -ano | grep LISTEN > /dev/null 2>&1 || echo none",
            "php -l a.php >/dev/null",
        ] {
            let p = parse(c);
            assert!(
                !p.ops.iter().any(|o| o.kind == Path
                    && o.action == Write
                    && (o.target.contains("dev/null") || o.target.eq_ignore_ascii_case("nul"))),
                "{c}: {:?}",
                p.ops
            );
        }
    }

    /// Found in the Mac live proof (step 31): macOS sed's in-place suffix (`-i ''`, `-i .bak`) was read as a file to
    /// write, so an edit inside the project became a grant question for an empty path.
    #[test]
    fn the_in_place_suffix_of_sed_is_not_a_file() {
        for cmd in [
            "sed -i '' -e 's/a/b/' test/x.js",
            "sed -i '' 's/a/b/' test/x.js",
            "sed -i .bak -e 's/a/b/' test/x.js",
            "sed -i -e 's/a/b/' test/x.js",
            "sed -i.bak 's/a/b/' test/x.js",
        ] {
            let p = parse(cmd);
            assert_eq!(p.ops, vec![Op::new(Path, "test/x.js", Write)], "{cmd}");
        }
    }

    #[test]
    fn substitutions_are_parsed_too() {
        let p = parse("echo \"today: $(date)\" && kill $(cat /tmp/app.pid)");
        assert!(
            p.ops.iter().any(|o| o.kind == Process && o.action == Stop),
            "{:?}",
            p.ops
        );
        assert!(p.ops.contains(&Op::new(Path, "/tmp/app.pid", Read)));
        let p = parse("x=`rm -rf /tmp/z`");
        assert!(
            p.ops.contains(&Op::new(Path, "/tmp/z", Delete)),
            "{:?}",
            p.ops
        );
    }

    #[test]
    fn hosts_and_names() {
        let p = parse(
            "ssh deploy@basevm376 'systemctl restart php-fpm' && curl -s https://qanuvi.com/",
        );
        assert_eq!(
            p.hosts(),
            vec!["basevm376".to_string(), "qanuvi.com".to_string()]
        );
        assert_eq!(
            url_host("https://user@host.example:8443/x?y"),
            Some("host.example".into())
        );
        assert_eq!(remote_spec("C:\\Users\\x"), None);
        assert_eq!(
            remote_spec("root@vm:/srv"),
            Some(("vm".into(), "/srv".into()))
        );
        assert_eq!(Action::parse("reload"), Some(Restart));
        assert_eq!(Kind::parse("folder"), Some(Path));
        assert_eq!(one("rm -rf x").2, Delete);
    }

    #[test]
    fn sql_is_classified() {
        assert_eq!(sql_action("SELECT 1; SHOW TABLES"), Read);
        assert_eq!(sql_action("UPDATE t SET a=1"), Write);
        assert_eq!(sql_action("DELETE FROM t WHERE id=3"), Write);
        assert_eq!(sql_action("delete from t"), Delete);
        assert_eq!(sql_action("select 1; drop table t"), Delete);
    }

    /// Found in the step 35 live run: `cd ~/x && sed -i ... tool.conf && echo done > notes.txt` was read as files in
    /// the project. Relative paths after a `cd` are under that folder.
    #[test]
    fn relative_paths_after_cd_are_under_that_folder() {
        let paths = |c: &str| -> Vec<Op> {
            parse(c)
                .ops
                .into_iter()
                .filter(|o| o.kind == Path)
                .collect()
        };
        assert_eq!(
            paths(
                "cd /Users/o/qc/out && sed -i '' 's/1/2/' tool.conf && echo done > notes.txt && cat ./tool.conf"
            ),
            vec![
                Op::new(Path, "/Users/o/qc/out/tool.conf", Write),
                Op::new(Path, "/Users/o/qc/out/notes.txt", Write),
                Op::new(Path, "/Users/o/qc/out/tool.conf", Read),
            ]
        );
        assert_eq!(
            paths("cd src && echo x > a.txt && cd lib && touch b.rs"),
            vec![
                Op::new(Path, "src/a.txt", Write),
                Op::new(Path, "src/lib/b.rs", Write)
            ]
        );
        assert_eq!(
            paths("cd && echo x > .zshrc.bak; popd; echo y > here.txt"),
            vec![
                Op::new(Path, "~/.zshrc.bak", Write),
                Op::new(Path, "here.txt", Write)
            ]
        );
        assert!(!parse("cd \"$TARGET\" && rm -rf build").unknown.is_empty());
        assert!(!parse("cd - && touch x").unknown.is_empty());
    }

    /// Step 69, from the qp-auth run on Windows (Git Bash): variables set earlier in the same command were left as
    /// `$T`, so `cp a.php $T/` wrote "outside the project". A plain value set alone (also after `export`), and
    /// `pid=$!`, are filled in; a value that holds a command's output, or one set only in front of a command, is not.
    #[test]
    fn variables_set_earlier_in_the_command_are_filled_in() {
        let ops = |c: &str| parse(c).ops;
        assert!(
            ops("T=/e/Wnmp/html/qpfixbase/tmp; cp a.php $T/").contains(&Op::new(
                Path,
                "/e/Wnmp/html/qpfixbase/tmp/",
                Write
            ))
        );
        let live = "cd /e/Wnmp/nginx-bins/default/www\nS=qanuvi/content/plugins/authenticate\n\
                    D=qpfixbase/content/plugins/qp-auth\ncp -r $S/plugin.php $S/inc $D/";
        let o = ops(live);
        assert!(
            o.contains(&Op::new(
                Path,
                "/e/Wnmp/nginx-bins/default/www/qanuvi/content/plugins/authenticate/plugin.php",
                Read
            )),
            "{o:?}"
        );
        assert!(
            o.contains(&Op::new(
                Path,
                "/e/Wnmp/nginx-bins/default/www/qpfixbase/content/plugins/qp-auth/",
                Write
            )),
            "{o:?}"
        );
        assert!(
            ops("export OUT=\"/e/Wnmp/html/qpfixbase/tmp\" && echo hi > \"$OUT/a.txt\"")
                .contains(&Op::new(Path, "/e/Wnmp/html/qpfixbase/tmp/a.txt", Write))
        );
        assert!(ops("B=/e/site; T=$B/tmp; touch $T/x").contains(&Op::new(
            Path,
            "/e/site/tmp/x",
            Write
        )));
        assert_eq!(
            one("php -S 127.0.0.1:8765 & pid=$!; sleep 1; kill $pid"),
            (Process, "$!".to_string(), Stop, None)
        );
        // Not filled: a command's output, and a value set only for the command after it.
        assert!(ops("T=$(pwd)/tmp; cp a.php $T/").contains(&Op::new(Path, "$T/", Write)));
        assert!(ops("D=/e/x cp a.php $D/").contains(&Op::new(Path, "$D/", Write)));
    }

    /// Step 69: a Windows drive path after a `cd` stays where it is (`E:/Wnmp/...` is not under the folder).
    #[test]
    fn a_drive_path_after_cd_is_not_put_under_the_folder() {
        assert!(
            parse("cd /e/Wnmp/html/qpfixbase && cp a.php E:/Wnmp/html/other/b.php")
                .ops
                .contains(&Op::new(Path, "E:/Wnmp/html/other/b.php", Write))
        );
        assert!(is_drive_path("E:/Wnmp") && is_drive_path("e:\\Wnmp") && is_drive_path("C:"));
        assert!(!is_drive_path("/e/Wnmp") && !is_drive_path("host:path") && !is_drive_path("a"));
    }

    /// Step 69 / 64: starting a local test server is read as one the step starts (so stopping it later is its own),
    /// also behind `cd`, `nohup` and `&`; a system web server or service is not.
    #[test]
    fn local_test_servers_the_step_starts_are_noted() {
        for c in [
            "cd /e/Wnmp/html/qpfixbase && php -S 127.0.0.1:8765 -t . > /tmp/srv.log 2>&1 &",
            "php -S localhost:8765 -t public",
            "nohup php -S 127.0.0.1:8765 router.php &",
            "python3 -m http.server 8000 &",
            "python -m http.server 8000 --bind 127.0.0.1",
            "npx serve -l 5000 &",
            "npm run dev &",
            "npm start",
            "pnpm dev",
            "node server.js &",
            "PORT=3000 nohup node server.js > /tmp/node.log 2>&1 &",
        ] {
            let p = parse(c);
            assert_eq!(p.servers.len(), 1, "{c}: {p:?}");
            assert!(p.unknown.is_empty(), "{c}: {p:?}");
            assert!(
                p.ops.iter().all(|o| o.kind != Service),
                "{c}: not a service: {p:?}"
            );
        }
        assert_eq!(
            parse("php -S 127.0.0.1:8765 -t public").servers,
            vec!["php -S 127.0.0.1:8765 -t public".to_string()]
        );
        for c in [
            "apachectl restart",
            "nginx -s reload",
            "systemctl restart php-fpm",
            "php tests/run.php",
            "npm test",
            "python3 -m pytest",
        ] {
            assert!(parse(c).servers.is_empty(), "{c}");
        }
        assert_eq!(
            one("nginx -s reload"),
            (Service, "nginx".into(), Restart, None)
        );
        assert_eq!(
            one("systemctl restart php-fpm"),
            (Service, "php-fpm".into(), Restart, None)
        );
    }
}
