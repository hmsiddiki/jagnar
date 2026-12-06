//! Jagnar as a small MCP server (`jagnar --mcp <project folder>`): read-only tools an agent calls to find code without
//! reading whole files. Every answer is short, plain text. Speaks JSON-RPC 2.0, one message per line, on stdin/stdout.

use crate::files;
use crate::index::ProjectIndex;
use serde_json::{Value, json};
use std::io::{BufRead, Write};
use std::path::{Path, PathBuf};

pub const SERVER_NAME: &str = "jagnar";
const PROTOCOL: &str = "2025-06-18";
const MAX_READ_LINES: usize = 300;

pub struct Server {
    root: PathBuf,
    index: ProjectIndex,
    /// The user's memory and the project it is searched for.
    memory: Option<(crate::store::Db, String)>,
    /// O3: where shortened tool output is kept, for `jagnar_retrieve` (a Claude Code session through the compression).
    retrieve: Option<PathBuf>,
}

/// The code-index tools (all read-only).
pub const INDEX_TOOLS: [&str; 5] = [
    "project_map",
    "find_symbol",
    "outline",
    "read_lines",
    "search",
];

/// The code-index tools in the shape OpenAI-compatible models take (for Jagnar's own agent, which calls them
/// directly instead of through MCP).
pub fn index_tool_definitions() -> Value {
    Value::Array(
        tools()
            .as_array()
            .into_iter()
            .flatten()
            .map(|t| {
                json!({"type": "function", "function": {
                    "name": t["name"], "description": t["description"], "parameters": t["inputSchema"]
                }})
            })
            .collect(),
    )
}

fn tools() -> Value {
    json!([
        {
            "name": "project_map",
            "description": "Folders and files of the project with how many definitions each has, to get oriented without listing everything. Ignored files are left out.",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string", "description": "Folder to start from, relative to the project. Default: the project folder."},
                "depth": {"type": "integer", "minimum": 1, "maximum": 4, "description": "How many folder levels to show (default 2)."}
            }}
        },
        {
            "name": "find_symbol",
            "description": "Find where functions, methods, classes and types are defined, by name (exact, prefix or part of the name; case-insensitive). Answers path:line for each, so you can read just those lines.",
            "inputSchema": {"type": "object", "properties": {
                "name": {"type": "string"},
                "kind": {"type": "string", "description": "Optional: function, method, class, interface, trait, enum, struct, type, module, constant, impl."}
            }, "required": ["name"]}
        },
        {
            "name": "outline",
            "description": "The definitions in one file with their line numbers, instead of reading the whole file.",
            "inputSchema": {"type": "object", "properties": {"path": {"type": "string"}}, "required": ["path"]}
        },
        {
            "name": "read_lines",
            "description": "Read a range of lines of a file (at most 300), with line numbers.",
            "inputSchema": {"type": "object", "properties": {
                "path": {"type": "string"},
                "start": {"type": "integer", "minimum": 1},
                "end": {"type": "integer", "minimum": 1}
            }, "required": ["path", "start", "end"]}
        },
        {
            "name": "search",
            "description": "Search the text of all project files (ignored files left out). Answers path:line: text, at most 60 results.",
            "inputSchema": {"type": "object", "properties": {
                "query": {"type": "string"},
                "regex": {"type": "boolean"},
                "case_sensitive": {"type": "boolean"}
            }, "required": ["query"]}
        }
    ])
}

fn memory_tools() -> Vec<Value> {
    vec![
        json!({
            "name": "reminder_add",
            "description": "Set a reminder for the user on this machine (Jagnar tells them at that time: a banner and an Inbox question with Done and Snooze; it works with no window open). Use it when the user asks to be reminded of something. Times are this machine's local time. Say back when it will come (the answer gives it).",
            "inputSchema": {"type": "object", "properties": {
                "text": {"type": "string", "description": "What to remind them of, short, in their words."},
                "at": {"type": "string", "description": "When: HH:MM (next time the clock shows it), YYYY-MM-DD HH:MM, or a delay like 45m, 2h, 1d."},
                "every": {"type": "string", "description": "Repeats: a period like 30m, 12h, 7d (first time: at, or one period from now)."},
                "daily": {"type": "string", "description": "Repeats daily at HH:MM instead (with days to pick weekdays)."},
                "days": {"type": "string", "description": "With daily: weekdays like 1-5 or mon,fri (1 is Monday)."}
            }, "required": ["text"]}
        }),
        json!({
            "name": "reminders_list",
            "description": "List this machine's reminders and tasks: what, when, and how the last run went.",
            "inputSchema": {"type": "object", "properties": {}}
        }),
        json!({
            "name": "memory_search",
            "description": "Search the user's memory for this project (rules, style, facts, decisions, past solutions, approved examples). The most relevant entries already came with the task; use this when you need more.",
            "inputSchema": {"type": "object", "properties": {"query": {"type": "string"}}, "required": ["query"]}
        }),
        json!({
            "name": "places_search",
            "description": "Search the index of places on this computer (folders and files Jagnar has looked at before) by name, to find where a project, folder or file is without searching whole drives. Names may be misheard or misspelt: they are matched by how they sound too. Answers paths, best fit first.",
            "inputSchema": {"type": "object", "properties": {"query": {"type": "string", "description": "The name or words to find, like \"jagnar project\"."}}, "required": ["query"]}
        }),
        json!({
            "name": "screen_look",
            "description": "Look at the user's screen on this computer: a picture of each screen and the list of open windows (title and program, front first). Use it when seeing the screen would help: an app that does not open or shows an error, a window or dialog the user talks about, checking what is on screen. Ask the user in the chat first (\"Shall I look at your screen?\") and look only after they say yes, unless they already asked you to look; never say you cannot see their screen. It only looks: it never clicks or types.",
            "inputSchema": {"type": "object", "properties": {}}
        }),
        json!({
            "name": "memory_suggest",
            "description": "Suggest a lasting entry for the user's memory: a decision made, a fact learned, a solution worth reusing. The user approves it first. Keep it short and specific. Part: \"project\" (this project only, the default), \"me\" (about the user, for every project) or \"tools\" (the user's tools and models).",
            "inputSchema": {"type": "object", "properties": {
                "kind": {"type": "string", "enum": ["fact", "decision", "solution", "rule", "style", "example"]},
                "title": {"type": "string"},
                "body": {"type": "string"},
                "part": {"type": "string", "enum": ["project", "me", "tools"]},
                "all_projects": {"type": "boolean", "description": "Same as part \"me\" (kept for older callers)."}
            }, "required": ["kind", "title", "body"]}
        }),
        json!({
            "name": "task_add",
            "description": "Make a task this machine runs by itself, once, on a timer or when the user presses Run, with no window open; each run is reported in the Inbox and the task's history (and by email or SMS when asked). Use it when the user wants a job done later or again and again. Before calling: ask the user only what you cannot find yourself (which mailbox, which template, how often); never put passwords or keys in the task: tell the user to add them as project secrets, which every run gets as environment variables. Jobs run in order and stop at the first that fails. Job kinds: agent (work said in words, done by an agent working alone in this project, or in the task's own folder when the chat has no project, under the run rules; say exactly what to do and what to report), plan (a plan file of this project, path from its root; several in a row are a plan list), command (a shell command). No time given: it runs only when asked.",
            "inputSchema": {"type": "object", "properties": {
                "title": {"type": "string", "description": "A short name the user will recognise."},
                "jobs": {"type": "array", "items": {"type": "object", "properties": {
                    "kind": {"type": "string", "enum": ["agent", "plan", "command"]},
                    "prompt": {"type": "string", "description": "agent: what to do, step by step, and what to report."},
                    "file": {"type": "string", "description": "plan: the plan file, from the project's root."},
                    "steps": {"type": "string", "description": "plan: only these steps, like 2-4 (optional)."},
                    "command": {"type": "string", "description": "command: the shell command."},
                    "budget": {"type": "number", "description": "agent or plan: most dollars it may spend (optional)."}
                }, "required": ["kind"]}},
                "at": {"type": "string", "description": "Once: HH:MM, YYYY-MM-DD HH:MM, or a delay like 2h (or the first time of a repeat)."},
                "every": {"type": "string", "description": "Repeats: a period like 30m, 12h, 7d."},
                "daily": {"type": "string", "description": "Repeats daily at HH:MM (with days to pick weekdays)."},
                "days": {"type": "string", "description": "With daily: like 1-5 or mon,fri."},
                "email": {"type": "boolean", "description": "Also report by email (set up in Jagnar's Settings, Notifications)."},
                "sms": {"type": "boolean", "description": "Also report by SMS."}
            }, "required": ["title", "jobs"]}
        }),
    ]
}

impl Server {
    pub fn new(root: &Path) -> Self {
        Self {
            root: root.to_path_buf(),
            index: ProjectIndex::default(),
            memory: None,
            retrieve: None,
        }
    }

    /// O3: serves `jagnar_retrieve` from the data folder's kept originals.
    pub fn with_retrieve(mut self, data_dir: &Path) -> Self {
        self.retrieve = Some(data_dir.to_path_buf());
        self
    }

    pub fn with_memory(mut self, db: crate::store::Db, scope: &str) -> Self {
        self.memory = Some((db, scope.to_string()));
        self
    }

    /// Answers one JSON-RPC message; notifications get no answer.
    #[cfg(test)]
    pub fn handle(&mut self, msg: &Value) -> Option<Value> {
        answer(self, msg)
    }

    /// Runs one tool and answers its text (Jagnar's own agent calls the tools this way).
    pub fn call(&mut self, name: &str, args: &Value) -> Result<String, String> {
        self.tool(name, args)
    }

    fn run(&mut self, name: &str, args: &Value) -> Value {
        if name == "screen_look" && self.memory.is_some() {
            return screen_look();
        }
        text_result(self.tool(name, args))
    }

    fn tool(&mut self, name: &str, args: &Value) -> Result<String, String> {
        let s = |k: &str| args[k].as_str().unwrap_or("").trim().to_string();
        if name == crate::compress::RETRIEVE_TOOL
            && let Some(dir) = &self.retrieve
        {
            return crate::compress::Store::new(dir).get(&s("id"), args["search"].as_str());
        }
        match name {
            "find_symbol" => {
                self.index.refresh(&self.root)?;
                let kind = s("kind");
                let hits =
                    self.index
                        .find(&s("name"), (!kind.is_empty()).then_some(kind.as_str()), 30);
                if hits.is_empty() {
                    return Ok(format!(
                        "No definition matching \"{}\". Try search for other uses of the text.",
                        s("name")
                    ));
                }
                Ok(hits
                    .iter()
                    .map(|h| {
                        let inside = h
                            .symbol
                            .container
                            .as_ref()
                            .map(|c| format!(" (in {c})"))
                            .unwrap_or_default();
                        format!(
                            "{}:{}  {} {}{}",
                            h.path, h.symbol.line, h.symbol.kind, h.symbol.name, inside
                        )
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            "outline" => {
                self.index.refresh(&self.root)?;
                let path = s("path").replace('\\', "/");
                let symbols = self.index.outline(&path).ok_or_else(|| {
                    format!("{path} is not an indexed source file (or does not exist).")
                })?;
                if symbols.is_empty() {
                    return Ok(format!("{path}: no definitions found."));
                }
                Ok(symbols
                    .iter()
                    .map(|sym| {
                        let indent = if sym.container.is_some() { "  " } else { "" };
                        format!("{indent}{}  {} {}", sym.line, sym.kind, sym.name)
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            "read_lines" => {
                let path = s("path");
                let start = args["start"].as_u64().unwrap_or(1).max(1) as usize;
                let end = args["end"].as_u64().unwrap_or(start as u64) as usize;
                if end < start {
                    return Err("end must not be before start.".into());
                }
                let end = end.min(start + MAX_READ_LINES - 1);
                let content = files::read_file(&self.root, &path)?;
                if content.binary || content.too_large {
                    return Err(format!("{path} is binary or too large to read here."));
                }
                let lines: Vec<&str> = content.text.lines().collect();
                if start > lines.len() {
                    return Err(format!("{path} has only {} lines.", lines.len()));
                }
                let width = end.min(lines.len()).to_string().len();
                Ok(lines[start - 1..end.min(lines.len())]
                    .iter()
                    .enumerate()
                    .map(|(i, l)| format!("{:>width$}  {}", start + i, l))
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            "search" => {
                let result = files::search(
                    &self.root,
                    &s("query"),
                    args["regex"].as_bool().unwrap_or(false),
                    args["case_sensitive"].as_bool().unwrap_or(false),
                    60,
                )?;
                if result.matches.is_empty() {
                    return Ok("No matches.".into());
                }
                let mut out: Vec<String> = result
                    .matches
                    .iter()
                    .map(|m| format!("{}:{}: {}", m.path, m.line, m.text.trim()))
                    .collect();
                if result.truncated {
                    out.push("(more matches not shown; narrow the search)".into());
                }
                Ok(out.join("\n"))
            }
            "project_map" => {
                self.index.refresh(&self.root)?;
                let depth = args["depth"].as_u64().unwrap_or(2).clamp(1, 4) as usize;
                let start = s("path").replace('\\', "/").trim_matches('/').to_string();
                Ok(self.map(&start, depth))
            }
            "places_search" => {
                let (db, _) = self
                    .memory
                    .as_ref()
                    .ok_or("The places index is not available here.")?;
                let found = crate::places::find(db, &s("query"), 15)?;
                if found.is_empty() {
                    return Ok(
                        "No place in the index fits; it fills as places are looked at.".into(),
                    );
                }
                Ok(found
                    .iter()
                    .map(|p| format!("- {} ({})", p.path, p.kind))
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            "memory_search" => {
                let (db, scope) = self
                    .memory
                    .as_ref()
                    .ok_or("The memory is not available here.")?;
                let found = crate::memory::search(db, Some(scope), &s("query"), 10)?;
                if found.is_empty() {
                    return Ok("Nothing in the user's memory matches.".into());
                }
                Ok(found
                    .iter()
                    .map(|e| {
                        let body: String = e.body.chars().take(600).collect();
                        format!("- [{}] {}: {}", e.kind, e.title, body)
                    })
                    .collect::<Vec<_>>()
                    .join("\n"))
            }
            "memory_suggest" => {
                let (db, scope) = self
                    .memory
                    .as_ref()
                    .ok_or("The memory is not available here.")?;
                let part = match s("part").as_str() {
                    p @ ("me" | "tools" | "project") => p.to_string(),
                    _ if args["all_projects"].as_bool().unwrap_or(false) => "me".into(),
                    _ if scope.is_empty() => "me".into(),
                    _ => "project".into(),
                };
                crate::memory::suggest(db, &s("kind"), &part, scope, &s("title"), &s("body"))?;
                Ok("Suggested. The user approves or dismisses it in Jagnar's Memory view; until then it is not used.".into())
            }
            "reminder_add" => {
                let (db, _) = self
                    .memory
                    .as_ref()
                    .ok_or("Reminders are not available here.")?;
                let zone = jiff::tz::TimeZone::system();
                let mut set = vec![("--remind".to_string(), s("text"))];
                for (k, f) in [
                    ("at", "--at"),
                    ("every", "--every"),
                    ("daily", "--daily"),
                    ("days", "--days"),
                ] {
                    if !s(k).trim().is_empty() {
                        set.push((f.to_string(), s(k)));
                    }
                }
                let task = crate::master::task_from_flags(&set, crate::tasks::now_ms(), &zone)?;
                let task: crate::tasks::NewTask =
                    serde_json::from_value(task).map_err(|e| e.to_string())?;
                let t = crate::tasks::add(db, &task)?;
                let when = t
                    .next_at
                    .map(|at| crate::tasks::clock(at, &zone))
                    .unwrap_or_default();
                Ok(format!(
                    "Reminder set: \"{}\" at {when} ({}). The user can change it in Jagnar's Reminders.",
                    t.title,
                    crate::master::task_when_text(&serde_json::json!(t.schedule))
                ))
            }
            "task_add" => {
                let (db, scope) = self
                    .memory
                    .as_ref()
                    .ok_or("Tasks are not available here.")?;
                let task = Self::task_from_tool(args, scope)?;
                let t = crate::tasks::add(db, &task)?;
                let zone = jiff::tz::TimeZone::system();
                let when = t
                    .next_at
                    .map(|at| format!(", first at {}", crate::tasks::clock(at, &zone)))
                    .unwrap_or_default();
                Ok(format!(
                    "Task set: \"{}\" ({}{when}), {} job(s). The user sees it in Jagnar's Tasks, can run it now, change or delete it.",
                    t.title,
                    crate::master::task_when_text(&serde_json::json!(t.schedule)),
                    t.jobs.len()
                ))
            }
            "reminders_list" => {
                let (db, _) = self
                    .memory
                    .as_ref()
                    .ok_or("Reminders are not available here.")?;
                let all =
                    serde_json::to_value(crate::tasks::list(db)?).map_err(|e| e.to_string())?;
                let all = all.as_array().cloned().unwrap_or_default();
                Ok(crate::master::task_list_lines(&all, &jiff::tz::TimeZone::system()).join("\n"))
            }
            _ => Err(format!("Unknown tool {name}.")),
        }
    }

    /// T3: the task a chat agent asks for; agent and plan jobs run in this chat's project (its scope); agent work in a
    /// chat with no project works in the task's own folder.
    fn task_from_tool(args: &Value, scope: &str) -> Result<crate::tasks::NewTask, String> {
        let s = |k: &str| args[k].as_str().unwrap_or("").trim().to_string();
        let mut set = vec![("--command".to_string(), "x".to_string())];
        for (k, f) in [
            ("at", "--at"),
            ("every", "--every"),
            ("daily", "--daily"),
            ("days", "--days"),
        ] {
            if !s(k).is_empty() {
                set.push((f.to_string(), s(k)));
            }
        }
        let schedule = crate::master::task_from_flags(
            &set,
            crate::tasks::now_ms(),
            &jiff::tz::TimeZone::system(),
        )?["schedule"]
            .clone();
        let needs_project = |kind: &str| {
            if scope.is_empty() {
                Err(format!(
                    "A {kind} job runs in a project; this chat has none."
                ))
            } else {
                Ok(scope.to_string())
            }
        };
        let mut jobs = Vec::new();
        for j in args["jobs"].as_array().into_iter().flatten() {
            let text = |k: &str| j[k].as_str().unwrap_or("").to_string();
            let budget = j["budget"].as_f64();
            jobs.push(match j["kind"].as_str().unwrap_or("") {
            "agent" => json!({"kind": "agent", "projectId": scope, "prompt": text("prompt"), "budget": budget}),
            "plan" => json!({"kind": "plan", "projectId": needs_project("plan")?, "file": text("file"),
                "steps": j["steps"].as_str(), "budget": budget}),
            "command" => json!({"kind": "command", "command": text("command")}),
            other => return Err(format!("A job is agent, plan or command, not \"{other}\".")),
        });
        }
        let mut tell = vec!["banner"];
        if args["email"].as_bool() == Some(true) {
            tell.push("email");
        }
        if args["sms"].as_bool() == Some(true) {
            tell.push("sms");
        }
        serde_json::from_value(json!({"kind": "task", "title": s("title"), "projectId": (!scope.is_empty()).then_some(scope),
        "jobs": jobs, "schedule": schedule, "tell": tell}))
    .map_err(|e| e.to_string())
    }

    /// A short tree: folders with their file and definition counts, down to `depth` levels.
    fn map(&self, start: &str, depth: usize) -> String {
        let (all, _) = files::list_files(&self.root).unwrap_or_default();
        let prefix = if start.is_empty() {
            String::new()
        } else {
            format!("{start}/")
        };
        let mut folders: std::collections::BTreeMap<String, (usize, usize)> =
            std::collections::BTreeMap::new();
        let mut top_files = Vec::new();
        for f in all.iter().filter(|f| f.starts_with(&prefix)) {
            let rest = &f[prefix.len()..];
            let parts: Vec<&str> = rest.split('/').collect();
            let defs = self.index.outline(f).map(|s| s.len()).unwrap_or(0);
            if parts.len() == 1 {
                top_files.push(format!(
                    "{rest}{}",
                    if defs > 0 {
                        format!(" ({defs} defs)")
                    } else {
                        String::new()
                    }
                ));
                continue;
            }
            for level in 1..=depth.min(parts.len() - 1) {
                let key = parts[..level].join("/");
                let e = folders.entry(key).or_default();
                e.0 += 1;
                e.1 += defs;
            }
        }
        let mut out = vec![format!(
            "{} indexed source files, {} definitions in the project.",
            self.index.file_count(),
            self.index.symbol_count()
        )];
        out.push(format!("{}/", if start.is_empty() { "." } else { start }));
        for (folder, (n, defs)) in folders.iter().take(200) {
            let level = folder.matches('/').count();
            out.push(format!(
                "{}{}/  {n} files, {defs} defs",
                "  ".repeat(level + 1),
                folder.rsplit('/').next().unwrap_or(folder)
            ));
        }
        for f in top_files.iter().take(60) {
            out.push(format!("  {f}"));
        }
        out.join("\n")
    }
}

/// A set of tools served over MCP.
pub trait Tools {
    fn name(&self) -> &'static str;
    fn instructions(&self) -> &'static str;
    fn list(&self) -> Value;
    /// Runs a tool and answers the MCP result (`content`, and `isError` when it failed).
    fn call(&mut self, name: &str, args: &Value) -> Value;
}

impl Tools for Server {
    fn name(&self) -> &'static str {
        SERVER_NAME
    }
    fn instructions(&self) -> &'static str {
        "Read-only code index of the project. Use find_symbol and outline to locate code, then read_lines for just the lines you need, instead of reading whole files."
    }
    fn list(&self) -> Value {
        let mut all = tools();
        if self.memory.is_some()
            && let Some(list) = all.as_array_mut()
        {
            list.extend(memory_tools());
        }
        if self.retrieve.is_some()
            && let Some(list) = all.as_array_mut()
        {
            let def = crate::compress::retrieve_tool_definition();
            let f = &def["function"];
            list.push(json!({"name": f["name"], "description": f["description"], "inputSchema": f["parameters"]}));
        }
        all
    }
    fn call(&mut self, name: &str, args: &Value) -> Value {
        self.run(name, args)
    }
}

/// A look at the user's screen for a chat agent (owner 2026-12-06: an agent said it could not see the screen):
/// each screen as a picture and the open windows as text. Only looks; the agent asks the user first (its description).
pub fn screen_look() -> Value {
    let look = json!({"maxSide": 1280, "windowsDeep": 0, "maxElements": 0});
    let seen = match crate::screen::run("see", &look) {
        Ok(v) => v,
        Err(e) => return text_result(Err(format!("Could not look at the screen: {e}"))),
    };
    let mut content: Vec<Value> = Vec::new();
    for sc in seen["screens"].as_array().into_iter().flatten() {
        if let Some(png) = sc["png"].as_str().filter(|p| !p.is_empty()) {
            content.push(json!({"type": "image", "data": png, "mimeType": "image/png"}));
        }
    }
    let windows: Vec<String> = seen["windows"]
        .as_array()
        .into_iter()
        .flatten()
        .filter(|w| w["minimized"] != true)
        .map(|w| {
            format!(
                "- {} ({})",
                w["title"].as_str().unwrap_or(""),
                w["app"].as_str().unwrap_or("")
            )
        })
        .collect();
    let notes: Vec<&str> = seen["notes"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .collect();
    let mut text = format!(
        "{} screen(s). Open windows, front first:
{}",
        content.len(),
        windows.join(
            "
"
        )
    );
    if !notes.is_empty() {
        text.push_str(&format!(
            "
Notes: {}",
            notes.join("; ")
        ));
    }
    content.push(json!({"type": "text", "text": text}));
    json!({"content": content})
}

/// A text answer, or a failed one.
pub fn text_result(r: Result<String, String>) -> Value {
    match r {
        Ok(t) => json!({"content": [{"type": "text", "text": t}]}),
        Err(e) => json!({"content": [{"type": "text", "text": e}], "isError": true}),
    }
}

/// Answers one JSON-RPC message; notifications get no answer.
pub fn answer(tools: &mut impl Tools, msg: &Value) -> Option<Value> {
    let id = msg.get("id").cloned()?;
    let method = msg["method"].as_str().unwrap_or("");
    let result = match method {
        "initialize" => Ok(json!({
            "protocolVersion": msg["params"]["protocolVersion"].as_str().unwrap_or(PROTOCOL),
            "capabilities": {"tools": {}},
            "serverInfo": {"name": tools.name(), "version": env!("CARGO_PKG_VERSION")},
            "instructions": tools.instructions()
        })),
        "ping" => Ok(json!({})),
        "tools/list" => Ok(json!({"tools": tools.list()})),
        "tools/call" => Ok(tools.call(
            msg["params"]["name"].as_str().unwrap_or(""),
            &msg["params"]["arguments"],
        )),
        _ => Err(json!({"code": -32601, "message": format!("Unknown method {method}")})),
    };
    Some(match result {
        Ok(r) => json!({"jsonrpc": "2.0", "id": id, "result": r}),
        Err(e) => json!({"jsonrpc": "2.0", "id": id, "error": e}),
    })
}

/// Runs a server until stdin closes.
pub fn serve(tools: &mut impl Tools) {
    let stdin = std::io::stdin();
    let mut stdout = std::io::stdout();
    for line in stdin.lock().lines().map_while(Result::ok) {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        if let Some(reply) = answer(tools, &msg)
            && writeln!(stdout, "{reply}")
                .and_then(|_| stdout.flush())
                .is_err()
        {
            break;
        }
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn chat_agents_can_look_at_the_screen_after_asking() {
        let tools = memory_tools();
        let look = tools.iter().find(|t| t["name"] == "screen_look").expect("screen_look offered");
        let d = look["description"].as_str().unwrap();
        assert!(d.contains("Ask the user in the chat first"));
        assert!(d.contains("never say you cannot see their screen"));
        assert!(d.contains("never clicks or types"));
    }
    use super::*;

    fn project() -> tempfile::TempDir {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        std::fs::create_dir_all(d.join("src/cart")).unwrap();
        std::fs::write(
            d.join("src/cart/Cart.php"),
            "<?php\nclass Cart\n{\n    public function total() {\n        return 1;\n    }\n}\n",
        )
        .unwrap();
        std::fs::write(
            d.join("src/run.ts"),
            "export function nextModel() {}\n// nextModel is used here\n",
        )
        .unwrap();
        std::fs::write(d.join("README.md"), "Readme\n").unwrap();
        dir
    }

    fn call(server: &mut Server, name: &str, args: Value) -> (String, bool) {
        let reply = server
            .handle(&json!({"jsonrpc": "2.0", "id": 7, "method": "tools/call", "params": {"name": name, "arguments": args}}))
            .unwrap();
        let r = &reply["result"];
        (
            r["content"][0]["text"].as_str().unwrap().to_string(),
            r["isError"].as_bool().unwrap_or(false),
        )
    }

    #[test]
    fn speaks_the_mcp_handshake_and_lists_tools() {
        let dir = project();
        let mut server = Server::new(dir.path());
        let init = server
            .handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "initialize", "params": {"protocolVersion": "2025-06-18"}}))
            .unwrap();
        assert_eq!(init["result"]["serverInfo"]["name"], "jagnar");
        assert_eq!(init["result"]["protocolVersion"], "2025-06-18");
        assert!(
            server
                .handle(&json!({"jsonrpc": "2.0", "method": "notifications/initialized"}))
                .is_none()
        );
        let list = server
            .handle(&json!({"jsonrpc": "2.0", "id": 2, "method": "tools/list"}))
            .unwrap();
        let names: Vec<&str> = list["result"]["tools"]
            .as_array()
            .unwrap()
            .iter()
            .map(|t| t["name"].as_str().unwrap())
            .collect();
        assert_eq!(
            names,
            vec![
                "project_map",
                "find_symbol",
                "outline",
                "read_lines",
                "search"
            ]
        );
        let unknown = server
            .handle(&json!({"jsonrpc": "2.0", "id": 3, "method": "nope"}))
            .unwrap();
        assert_eq!(unknown["error"]["code"], -32601);
    }

    #[test]
    fn tools_answer_briefly() {
        let dir = project();
        let mut server = Server::new(dir.path());
        let (text, err) = call(&mut server, "find_symbol", json!({"name": "total"}));
        assert!(!err);
        assert_eq!(text, "src/cart/Cart.php:4  method total (in Cart)");
        let (outline, _) = call(&mut server, "outline", json!({"path": "src/cart/Cart.php"}));
        assert_eq!(outline, "2  class Cart\n  4  method total");
        let (lines, _) = call(
            &mut server,
            "read_lines",
            json!({"path": "src/cart/Cart.php", "start": 4, "end": 5}),
        );
        assert_eq!(
            lines,
            "4      public function total() {\n5          return 1;"
        );
        let (found, _) = call(&mut server, "search", json!({"query": "nextModel"}));
        assert_eq!(found.lines().count(), 2);
        let (map, _) = call(&mut server, "project_map", json!({}));
        assert!(map.contains("src/  2 files, 3 defs"), "{map}");
        assert!(map.contains("cart/  1 files, 2 defs"), "{map}");
        assert!(map.contains("README.md"), "{map}");
    }

    #[test]
    fn refuses_paths_outside_the_project_and_bad_ranges() {
        let dir = project();
        let mut server = Server::new(dir.path());
        assert!(
            call(
                &mut server,
                "read_lines",
                json!({"path": "../secret.txt", "start": 1, "end": 2})
            )
            .1
        );
        assert!(
            call(
                &mut server,
                "read_lines",
                json!({"path": "src/run.ts", "start": 5, "end": 2})
            )
            .1
        );
        assert!(
            call(
                &mut server,
                "read_lines",
                json!({"path": "src/run.ts", "start": 99, "end": 100})
            )
            .1
        );
        assert!(call(&mut server, "outline", json!({"path": "missing.php"})).1);
        assert!(call(&mut server, "nope", json!({})).1);
        let (none, err) = call(&mut server, "find_symbol", json!({"name": "zzzz"}));
        assert!(!err && none.starts_with("No definition"));
    }

    /// T3: a chat makes a task in its own project: agent and plan jobs get the chat's project, a repeat and SMS as
    /// asked; with no project a chat can only make command tasks.
    #[test]
    fn a_chat_makes_a_task_in_its_project() {
        let dir = project();
        let db = crate::store::Db::open_in_memory().unwrap();
        let mut server = Server::new(dir.path()).with_memory(db.clone(), "p1");
        let (text, err) = call(
            &mut server,
            "task_add",
            json!({"title": "Weekly log tidy", "every": "7d", "sms": true, "jobs": [
                {"kind": "agent", "prompt": "Delete logs older than 30 days and say how many."},
                {"kind": "plan", "file": "docs/PLAN-CLEAN.md", "steps": "2-3"},
                {"kind": "command", "command": "df -h"}
            ]}),
        );
        assert!(!err, "{text}");
        assert!(
            text.starts_with("Task set: \"Weekly log tidy\" (every 7 d"),
            "{text}"
        );
        let t = &crate::tasks::list(&db).unwrap()[0];
        assert_eq!(t.project_id.as_deref(), Some("p1"));
        assert_eq!(t.tell, ["banner", "sms"]);
        assert_eq!(t.jobs.len(), 3);
        assert!(
            matches!(&t.jobs[0], crate::tasks::Job::Agent { project_id, .. } if project_id == "p1")
        );
        assert!(matches!(&t.jobs[1], crate::tasks::Job::Plan { steps: Some(s), .. } if s == "2-3"));
        let mut none = Server::new(dir.path()).with_memory(db.clone(), "");
        let (text, err) = call(
            &mut none,
            "task_add",
            json!({"title": "x", "jobs": [{"kind": "agent", "prompt": "do it"}]}),
        );
        assert!(!err, "agent work needs no project: {text}");
        let (text, err) = call(
            &mut none,
            "task_add",
            json!({"title": "x", "jobs": [{"kind": "plan", "file": "PLAN.md"}]}),
        );
        assert!(err && text.contains("this chat has none"), "{text}");
        let (text, err) = call(
            &mut none,
            "task_add",
            json!({"title": "x", "jobs": [{"kind": "ftp"}]}),
        );
        assert!(err && text.contains("agent, plan or command"), "{text}");
    }

    #[test]
    fn memory_tools_search_and_suggest_for_the_user_to_approve() {
        let dir = project();
        let db = crate::store::Db::open_in_memory().unwrap();
        crate::memory::save(
            &db,
            &crate::memory::Entry {
                id: String::new(),
                kind: "decision".into(),
                part: String::new(),
                scope: "p1".into(),
                title: "Money in cents".into(),
                body: "Totals are integer cents.".into(),
                tags: String::new(),
                status: "active".into(),
                source: "user".into(),
                created_at: 0,
                updated_at: 0,
                uses: 0,
            },
        )
        .unwrap();
        let mut plain = Server::new(dir.path());
        let names = |s: &mut Server| -> Vec<String> {
            s.handle(&json!({"jsonrpc": "2.0", "id": 1, "method": "tools/list"}))
                .unwrap()["result"]["tools"]
                .as_array()
                .unwrap()
                .iter()
                .map(|t| t["name"].as_str().unwrap().to_string())
                .collect()
        };
        assert!(!names(&mut plain).contains(&"memory_search".to_string()));
        let mut server = Server::new(dir.path()).with_memory(db.clone(), "p1");
        assert!(names(&mut server).contains(&"memory_suggest".to_string()));
        let (found, _) = call(
            &mut server,
            "memory_search",
            json!({"query": "cart total cents"}),
        );
        assert!(found.starts_with("- [decision] Money in cents"), "{found}");
        let (said, err) = call(
            &mut server,
            "memory_suggest",
            json!({"kind": "fact", "title": "Tests use node --test", "body": "Run npm test."}),
        );
        assert!(!err && said.starts_with("Suggested"));
        assert!(
            crate::memory::list(&db, Some("p1"), false).unwrap().len() == 1,
            "not used until approved"
        );
        assert_eq!(crate::memory::list(&db, Some("p1"), true).unwrap().len(), 2);
        let (_, err) = call(
            &mut server,
            "memory_suggest",
            json!({"kind": "fact", "part": "tools", "title": "Uses Ollama", "body": "On the GPU."}),
        );
        assert!(!err);
        let all = crate::memory::list(&db, None, true).unwrap();
        let tools = all.iter().find(|e| e.title == "Uses Ollama").unwrap();
        assert_eq!(
            (
                tools.part.as_str(),
                tools.scope.as_str(),
                tools.status.as_str()
            ),
            ("tools", "", "suggested")
        );
        let first = all
            .iter()
            .find(|e| e.title.starts_with("Tests use"))
            .unwrap();
        assert_eq!(
            (first.part.as_str(), first.scope.as_str()),
            ("project", "p1")
        );
    }
}
