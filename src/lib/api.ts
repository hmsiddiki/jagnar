/** Typed calls into the Rust core (src-tauri/src/lib.rs). */
import { Channel } from "@tauri-apps/api/core";
// Calls for a server's projects go to that server (Milestone 16); the rest to this PC.
import { routed as invoke } from "./remote";
import { plainGate } from "./gate";
import type { PhpInfo } from "./dap/protocol";
import { termWriteQueue } from "./termWriteQueue";

export interface ProjectSettings {
  run_command: string;
  test_command: string;
  preview_url: string;
  /** Where plan steps' changes come from for reviews: "" / "jagnar" (own snapshots) or "git". */
  changes_from?: string;
  /** What a plan run may do while nobody is there (24y), set on the card before the run. */
  run_rules?: import("./plan/runRules").RunRules;
  /** PM e: the plans' notes from before the project memory were read once into suggestions (kept by the core). */
  memory_read?: boolean;
  /** 24y Y8: how a plan run test-builds the app; {out} and {data} are filled in by Jagnar. */
  test_build?: TestBuild;
}

/** A project's test build recipe (24y Y8), run after a step that has the line "Check: test build". */
export interface TestBuild {
  build: string;
  start: string;
  check: string;
  /** Free memory (GB) the build waits for; absent or 0 = 4 GB. */
  min_free_gb?: number;
}

/** Jagnar's own record of a project's files (git or not). */
export interface SnapshotTaken {
  id: string;
  files: number;
  stored: number;
  truncated: boolean;
  ms: number;
  /** The `also` folders no git repository sees. */
  git_blind: string[];
}

export interface SnapshotChanges {
  changes: { path: string; kind: "added" | "changed" | "deleted"; diff: string }[];
  /** With git chosen: changed files git cannot see (shown from Jagnar's snapshot). */
  unseen: string[];
  /** The snapshot taken now. */
  after: string;
}

export interface Project {
  id: string;
  name: string;
  path: string;
  kind: string;
  tags: string[];
  settings: ProjectSettings;
  added_at: number;
  last_opened_at: number;
  /** g2: its folder is not there any more (deleted, moved or renamed outside Jagnar). */
  missing?: boolean;
  /** The server (master without a window) the project is on; absent for this PC. Set by the window only. */
  master?: string;
}

export interface Entry {
  name: string;
  path: string;
  is_dir: boolean;
  size: number;
  /** Left out by .gitignore (shown greyed). */
  ignored: boolean;
}

export interface FileContent {
  path: string;
  text: string;
  hash: string;
  size: number;
  binary: boolean;
  too_large: boolean;
}

/** s3: what changed in a project folder (`more`: more than were listed; `ping`: only a check the window is there). */
export interface FileChanges {
  paths?: string[];
  git?: boolean;
  more?: boolean;
  ping?: boolean;
}

/** s2: one part of a file too big for the editor (read-only). */
export interface FilePart {
  text: string;
  offset: number;
  next: number;
  size: number;
}

export interface SearchMatch {
  path: string;
  line: number;
  column: number;
  text: string;
  /** Where the matches are in `text` (characters, [start, end)). */
  spans: [number, number][];
  /** How many matches the line has. */
  count: number;
}

/** How to search (15k). */
export interface SearchOptions {
  regex: boolean;
  caseSensitive: boolean;
  wholeWord: boolean;
  /** Comma-separated globs, for example "src/**, *.php"; empty: every file. */
  include: string;
  exclude: string;
}

export interface SearchResult {
  matches: SearchMatch[];
  files_searched: number;
  truncated: boolean;
}

/** A folder of a machine and the folders in it (a server's own folder picker). */
export interface Folders {
  path: string;
  parent: string | null;
  dirs: { name: string; path: string }[];
}

export interface Shell {
  id: string;
  label: string;
  program: string;
  args: string[];
}

export type TermEvent = { kind: "data"; data: string } | { kind: "exit"; code: number | null };

/**
 * Unsaved editor text kept on its machine while the switcher shows another one (24z3 Part B2). An agent's own
 * configuration file has an empty project, its tab key as the path and what reopens it in meta (JSON).
 */
export interface Draft {
  projectId: string;
  path: string;
  text: string;
  /** The file's fingerprint when the changes began: a file changed since shows a conflict on save. */
  hash: string;
  meta?: string;
}

/** What a language server sends (15i): whole protocol messages, lines of its log, its end. */
export type LspEvent =
  { kind: "message"; text: string } | { kind: "log"; text: string } | { kind: "exit"; code: number | null };

/** What a debug adapter sends (15i part 3): messages per connection, its log, a closed connection, its end. */
export type DapEvent =
  | { kind: "message"; conn: number; text: string }
  | { kind: "log"; text: string }
  | { kind: "closed"; conn: number }
  | { kind: "exit"; code: number | null };

/**
 * A chat's handover as the master tells it (step 59): offered (the setting asks first), asking the old session for
 * its note, starting / linking the new session, sending it the messages held meanwhile, a starred chat's note kept
 * for the owner (noted), or failed (the chat stays as it was).
 */
export interface ChatHandover {
  from: string;
  stage: "offer" | "asking" | "starting" | "linking" | "sending" | "noted" | "failed";
  held?: string[];
  to?: string | null;
  noteOnly?: boolean;
  note?: string | null;
  context?: number;
  error?: string;
}

/** A debugger Jagnar knows, and whether it is installed. */
export interface DapStatus {
  id: string;
  label: string;
  /** The launch.json `type` values it serves. */
  types: string[];
  installed: boolean;
  version: string;
  install: string;
  missing: string;
}

/** A language server Jagnar knows, and whether it is on this computer. */
export interface LspStatus {
  id: string;
  label: string;
  serves: string;
  /** "jagnar" (installed by Jagnar), "path" (found on this computer), "" (not installed). */
  found: "jagnar" | "path" | "";
  /** What installing does; empty when it cannot be installed here. */
  install: string;
  /** Why it cannot be installed here. */
  missing: string;
}

export interface GitChange {
  path: string;
  status: string;
  staged: boolean;
  untracked: boolean;
  deleted: boolean;
}

export interface GitStatus {
  is_repo: boolean;
  branch: string;
  changes: GitChange[];
  upstream: string;
  ahead: number;
  behind: number;
}

/** A file in the last commit and in the staging area (null where it is not there). */
export interface GitVersions {
  head: string | null;
  index: string | null;
}

export interface GitBranch {
  name: string;
  current: boolean;
  remote: boolean;
}

export interface GitStash {
  index: number;
  message: string;
}

export interface GitCommit {
  sha: string;
  short: string;
  author: string;
  date: string;
  subject: string;
}

export interface GitBlame {
  sha: string;
  author: string;
  time: number;
  summary: string;
  uncommitted: boolean;
}

/** A standing approval: "edits" (all file changes) or a tool name; secondsLeft null while the session runs. */
export interface Grant {
  group: string;
  secondsLeft: number | null;
}

export interface AgentInfo {
  available: boolean;
  path: string;
  version: string;
}

export interface AgentConfigFile {
  id: string;
  label: string;
  scope: "user" | "project";
  display: string;
  exists: boolean;
}

/** An agent session that changed a file. */
export interface FileTouch {
  sessionId: string;
  title: string;
  agent: string;
  model: string;
  updatedAt: number;
  edits: number;
}

/** A file or web page attached to a message: an image the agent sees, or text it reads. */
export interface Attachment {
  name: string;
  kind: "image" | "text" | "page";
  mediaType: string;
  data: string;
}

/** A part of a chat's lines (see `api.agent.page`). */
export interface HistoryPage {
  lines: string[];
  times: number[];
  from: number;
  total: number;
}

export interface Session {
  id: string;
  project_id: string;
  title: string;
  agent: string;
  model: string;
  mode: string;
  status: "running" | "waiting" | "idle" | "stopped" | "failed" | "ended";
  agent_session_id: string | null;
  input_tokens: number;
  output_tokens: number;
  cache_read_tokens: number;
  cost_usd: number;
  duration_ms: number;
  created_at: number;
  updated_at: number;
  /** The session this one goes on from after a chat handover (24s). */
  continues_from?: string | null;
  /** This chat never hands over by itself (24s). */
  handover_off?: boolean;
  /** The chat is starred (24s part 2): listed under Saved and not deleted while starred. */
  saved?: boolean;
}

export type AgentEvent =
  | { kind: "line"; line: string }
  | { kind: "session"; session: Session }
  | { kind: "error"; text: string }
  | { kind: "exit"; code: number | null }
  /** Where the chat's handover is (run by the master, step 59); null when none is under way. */
  | { kind: "handover"; handover: ChatHandover | null };

/** Errors from the core arrive as plain strings; make sure callers always get readable text. */
export function errorText(e: unknown): string {
  // O1 (f): a sign-in refusal from the core, in plain words.
  if (typeof e === "string") return plainGate(e);
  if (e instanceof Error) return plainGate(e.message);
  return String(e);
}

/** A project's plan run as the core shows it (`plan_run_state`, the "jagnar-run" event). */
export interface RunView {
  projectId: string;
  run: import("./plan/runner").PlanRun | null;
  /** A run goes on (its steps, its waits). */
  running: boolean;
  /** A finishing pass goes on. */
  finishing: boolean;
  waitingAnswers: number;
  /** Milliseconds: the run waits for a usage limit to reset. */
  waitingUntil: number | null;
  /** Y7: what is down while the run waits for it ("the proxy at 127.0.0.1:8787 is not answering"). */
  waitingHealth?: string | null;
  currentModel: string;
  notices: string[];
  pausing: boolean;
  stopping: boolean;
  /** Jagnar runs the project's checks now. */
  checking: boolean;
  /** Y8 (y9-7): the step's test build runs now. */
  testBuilding?: boolean;
  /** Y8: the step's test build waits for free memory: the GB it needs. */
  waitingMemory?: number | null;
  /** The step's agent session at work. */
  sessionId: string | null;
  /** Owner messages typed into the step's chat that its turn has not taken yet. */
  waitingMessages: number;
  /** The last run or pass could not start, or ended with an error. */
  error: string | null;
}

export interface AgentView {
  url: string;
  title: string;
  updated: number;
  shot: boolean;
  shot_updated: number | null;
  /** The page's DevTools address on its machine (LM1), set once the browser is open. */
  cdp?: string;
  /** When the agent last asked to show its browser live (LM3). */
  watch?: number;
}

/** What a live picture of an agent's test browser streams (LM1). */
export type LiveEvent = { frame: string; width: number; height: number } | { ended: string };

export interface InspectorShot {
  image: string;
  url: string;
  title: string;
  scroll: number;
  width: number;
  height: number;
}

export interface PickedElement {
  selector: string;
  what: string;
  text: string;
  html: string;
  url: string;
  title: string;
  /** Ready-made text to hand the agent. */
  note: string;
}

/** An entry of the user's memory (Milestone 17). */
export interface MemoryEntry {
  id: string;
  kind: "rule" | "style" | "fact" | "decision" | "solution" | "example" | "skill";
  /**
   * About me ("me") and Tools and models ("tools") are account memory and travel through the memory disk; This project
   * ("project") stays on the machine that has the project (24z3 D8).
   */
  part: "me" | "project" | "tools";
  /** The project id of a This project entry, else "". */
  scope: string;
  title: string;
  body: string;
  tags: string;
  status: "active" | "suggested";
  source: "user" | "agent";
  created_at: number;
  updated_at: number;
  uses: number;
}

export interface MemorySlice {
  text: string;
  ids: string[];
  left_out: number;
}

/** The shown machine's answer about Claude Code's models (`claude_models`). */
export interface ClaudeModelsAnswer {
  source: "claude-code" | "built-in";
  /** The Claude Code version that answered ("" for the built-in list). */
  version: string;
  models: unknown[];
}

export const api = {
  startupPath: () => invoke<string | null>("startup_path"),
  projects: {
    list: () => invoke<Project[]>("projects_list"),
    add: (path: string) => invoke<Project>("projects_add", { path }),
    remove: (id: string) => invoke<void>("projects_remove", { id }),
    update: (id: string, name: string, settings: ProjectSettings) =>
      invoke<Project>("projects_update", { id, name, settings }),
    touch: (id: string) => invoke<void>("projects_touch", { id }),
    redetect: (id: string) => invoke<Project>("projects_redetect", { id }),
    /** g2: points a project whose folder was moved or renamed at its new place. */
    move: (id: string, path: string) => invoke<Project>("projects_move", { id, path }),
    /** A master's folders, for picking a project folder there (an empty path is its home folder). */
    folders: (path: string) => invoke<Folders>("dirs_list", { path }),
  },
  files: {
    listDir: (projectId: string, path: string) => invoke<Entry[]>("files_list_dir", { projectId, path }),
    listAll: (projectId: string) => invoke<{ files: string[]; truncated: boolean }>("files_list_all", { projectId }),
    /** Every Markdown file, ignore rules or not (task lists can sit in any folder). */
    markdown: (projectId: string) => invoke<string[]>("files_markdown", { projectId }),
    /** The plans among them, found on the master (PLAN-LIVE-VIEW step 5); older masters do not know it. */
    plans: (projectId: string) => invoke<string[]>("files_plans", { projectId }),
    /** Files modified since a moment (ms since 1970): what a plan step changed. */
    changedSince: (projectId: string, sinceMs: number) =>
      invoke<string[]>("files_changed_since", { projectId, sinceMs: Math.floor(sinceMs) }),
    /** Jagnar's own snapshot of the project's files; `also`: folders followed whatever ignore rules say. */
    snapshot: (projectId: string, also: string[] = []) => invoke<SnapshotTaken>("snapshots_take", { projectId, also }),
    /** What changed since a snapshot (each file's diff); `git`: the user chose git's diffs where git sees a file. */
    changesSince: (projectId: string, before: string, also: string[], git: boolean, skip: string | null = null) =>
      invoke<SnapshotChanges>("snapshots_changes", { projectId, before, also, git, skip }),
    /** Adds to a plan step's log (under .jagnar/plan-logs). */
    logAppend: (projectId: string, path: string, text: string) =>
      invoke<void>("files_log_append", { projectId, path, text }),
    read: (projectId: string, path: string) => invoke<FileContent>("files_read", { projectId, path }),
    /**
     * A file read again (PLAN-LIVE-VIEW step 5): null while it is still the version with `hash`, whose text the
     * master then does not send again (an older master sends it; the hash says the same).
     */
    readIfChanged: async (projectId: string, path: string, hash: string): Promise<FileContent | null> => {
      const r = await invoke<FileContent | { hash: string; same: true }>("files_read", {
        projectId,
        path,
        unlessHash: hash || null,
      });
      return "same" in r || (hash && r.hash === hash) ? null : r;
    },
    /** s3: changes in the project folder made outside Jagnar, as they happen (older masters refuse it). */
    watch: (projectId: string, onEvent: Channel<FileChanges>) => invoke<void>("files_watch", { projectId, onEvent }),
    readPart: (projectId: string, path: string, offset: number) =>
      invoke<FilePart>("files_read_part", { projectId, path, offset }),
    write: (projectId: string, path: string, text: string, expectedHash: string | null) =>
      invoke<string>("files_write", { projectId, path, text, expectedHash }),
    /** A new empty file or folder (never replaces one that is there). */
    create: (projectId: string, path: string, folder: boolean) =>
      invoke<void>("files_create", { projectId, path, folder }),
    /** Renames or moves a file or folder inside the project (never replaces). */
    rename: (projectId: string, from: string, to: string) => invoke<void>("files_rename", { projectId, from, to }),
    /** Moves a file or folder to the Recycle Bin. */
    trash: (projectId: string, path: string) => invoke<void>("files_trash", { projectId, path }),
    search: (projectId: string, query: string, regex: boolean, caseSensitive: boolean) =>
      invoke<SearchResult>("files_search", { projectId, query, regex, caseSensitive }),
    /** Search with every option: whole words, files to include and leave out. */
    find: (projectId: string, query: string, options: SearchOptions) =>
      invoke<SearchResult>("files_search", {
        projectId,
        query,
        regex: options.regex,
        caseSensitive: options.caseSensitive,
        options,
      }),
    /** Replaces the matches in the project's files (only in `paths` when given). */
    replace: (projectId: string, query: string, options: SearchOptions, replacement: string, paths?: string[]) =>
      invoke<{ files: number; replacements: number }>("files_replace", {
        projectId,
        query,
        options,
        replacement,
        paths: paths ?? null,
      }),
  },
  term: {
    shells: () => invoke<Shell[]>("term_shells"),
    spawn: (
      projectId: string,
      shell: string,
      cols: number,
      rows: number,
      onEvent: (e: TermEvent) => void,
      dir: string | null = null,
    ) => {
      const channel = new Channel<TermEvent>();
      channel.onmessage = onEvent;
      return invoke<string>("term_spawn", { projectId, shell, cols, rows, dir, onEvent: channel });
    },
    /** A setup install in a terminal on the shown machine (24z3 D2); typing and closing go through write and kill. */
    installStart: (tool: string, cols: number, rows: number, onEvent: (e: TermEvent) => void) => {
      const channel = new Channel<TermEvent>();
      channel.onmessage = onEvent;
      return invoke<string>("setup_install_start", { tool, cols, rows, onEvent: channel });
    },
    /** In order on every hop (z3): one write on its way per terminal, what is typed meanwhile goes as one after it. */
    write: termWriteQueue((id, data) => invoke<void>("term_write", { id, data })),
    resize: (id: string, cols: number, rows: number) => invoke<void>("term_resize", { id, cols, rows }),
    kill: (id: string) => invoke<void>("term_kill", { id }),
    /** The switcher hides the terminal's machine (24z3 Part B2): the shell goes on there, its output is kept. */
    detach: (id: string) => invoke<void>("term_detach", { id }),
    /** Its machine is shown again: the kept output comes first (and its end, if it ended), then what follows. */
    attach: (id: string, onEvent: (e: TermEvent) => void) => {
      const channel = new Channel<TermEvent>();
      channel.onmessage = onEvent;
      return invoke<void>("term_attach", { id, onEvent: channel });
    },
  },
  lsp: {
    // Language servers are the interface's (migration M1): the app runs them through a master's pipes, This PC's own
    // master with no `master` (M5c); these calls never go to a master themselves.
    statuses: (master: string | null) => invoke<LspStatus[]>("lsp_statuses", { master }),
    /** `onLine` gets the install's output lines while it runs (npm or rustup, on that machine). */
    install: (id: string, master: string | null, onLine: (line: string) => void = () => {}) => {
      const channel = new Channel<string>();
      channel.onmessage = onLine;
      return invoke<LspStatus>("lsp_install", { id, master, onLine: channel });
    },
    start: (projectId: string, id: string, master: string | null, onEvent: (e: LspEvent) => void) => {
      const channel = new Channel<LspEvent>();
      channel.onmessage = onEvent;
      return invoke<string>("lsp_start", { projectId, id, master, onEvent: channel });
    },
    send: (key: string, text: string) => invoke<void>("lsp_send", { key, text }),
    stop: (key: string) => invoke<void>("lsp_stop", { key }),
    /** Stops this window's servers (before the interface reloads). */
    stopWindow: () => invoke<void>("lsp_stop_window"),
  },
  dap: {
    // Debuggers are the interface's (migration M1d): the app runs them through a master's pipes, This PC's own
    // master with no `master` (M5c); these calls never go to a master themselves.
    statuses: (master: string | null) => invoke<DapStatus[]>("dap_statuses", { master }),
    install: (id: string, master: string | null) => invoke<DapStatus>("dap_install", { id, master }),
    /** PHP on that machine and its Xdebug (with the Xdebug file chosen in its Settings, "" for none). */
    php: (xdebugFile: string, master: string | null) => invoke<PhpInfo>("dap_php", { xdebugFile, master }),
    start: (projectId: string, id: string, master: string | null, onEvent: (e: DapEvent) => void) => {
      const channel = new Channel<DapEvent>();
      channel.onmessage = onEvent;
      return invoke<string>("dap_start", { projectId, id, master, onEvent: channel });
    },
    /** One more connection to a server adapter (a child session). */
    connect: (key: string) => invoke<number>("dap_connect", { key }),
    send: (key: string, conn: number, text: string) => invoke<void>("dap_send", { key, conn, text }),
    stop: (key: string) => invoke<void>("dap_stop", { key }),
    stopWindow: () => invoke<void>("dap_stop_window"),
  },
  git: {
    status: (projectId: string) => invoke<GitStatus>("git_status", { projectId }),
    diff: (projectId: string, path: string) => invoke<string>("git_diff", { projectId, path }),
    stage: (projectId: string, path: string) => invoke<void>("git_stage", { projectId, path }),
    revert: (projectId: string, path: string) => invoke<void>("git_revert", { projectId, path }),
    versions: (projectId: string, path: string) => invoke<GitVersions>("git_versions", { projectId, path }),
    setIndex: (projectId: string, path: string, text: string) =>
      invoke<void>("git_set_index", { projectId, path, text }),
    unstage: (projectId: string, path: string) => invoke<void>("git_unstage", { projectId, path }),
    stageAll: (projectId: string) => invoke<void>("git_stage_all", { projectId }),
    commit: (projectId: string, message: string, amend: boolean, all: boolean) =>
      invoke<string>("git_commit", { projectId, message, amend, all }),
    sync: (projectId: string, action: "fetch" | "pull" | "push") => invoke<string>("git_sync", { projectId, action }),
    branches: (projectId: string) => invoke<GitBranch[]>("git_branches", { projectId }),
    switch: (projectId: string, name: string, create: boolean) =>
      invoke<void>("git_switch", { projectId, name, create }),
    stashes: (projectId: string) => invoke<GitStash[]>("git_stashes", { projectId }),
    stash: (projectId: string, action: "push" | "pop" | "apply" | "drop", index = 0, message = "") =>
      invoke<void>("git_stash", { projectId, action, index, message }),
    log: (projectId: string, path: string | null, max = 50) => invoke<GitCommit[]>("git_log", { projectId, path, max }),
    show: (projectId: string, sha: string, path: string | null) => invoke<string>("git_show", { projectId, sha, path }),
    blame: (projectId: string, path: string, line: number) => invoke<GitBlame>("git_blame", { projectId, path, line }),
  },
  /** Files and web pages for the next message (the composer's + menu). */
  attachments: {
    file: (path: string) => invoke<Attachment>("attachment_file", { path }),
    page: (url: string) => invoke<Attachment>("attachment_page", { url }),
    /** lx1: the system clipboard's picture (PNG, base64), for a paste the web view handed over without it. */
    clipboardImage: () => invoke<string | null>("clipboard_image"),
  },
  /** A conversation's Markdown export, saved on this computer (24n). */
  exportSave: (path: string, text: string) => invoke<void>("export_save", { path, text }),
  /** Jagnar's remote knowledge (24c): the signed file's text, its signature checked. */
  knowledge: {
    fetch: (url = "") => invoke<string>("knowledge_fetch", { url }),
  },
  /** Jagnar core's own models (24b). */
  core: {
    /** A short decision from the free models, asked one after another: [the model that answered, its text]. */
    decide: (setup: string, system: string, prompt: string) =>
      invoke<[string, string]>("core_decide", { setup, system, prompt }),
  },
  agent: {
    info: () => invoke<AgentInfo>("agent_info"),
    /**
     * The models the shown machine's Claude Code offers (claude_models.rs): its kept answer, or with `fresh` after
     * asking Claude Code again when its version changed. `models` is empty when it never answered.
     */
    claudeModels: (fresh: boolean) => invoke<ClaudeModelsAnswer>("claude_models", { fresh }),
    sessions: (projectId: string) => invoke<Session[]>("agent_sessions", { projectId }),
    events: (sessionId: string) => invoke<string[]>("agent_session_events", { sessionId }),
    /** When each event line arrived (seconds; 0 for old lines), in the order of `events`. */
    times: (sessionId: string) => invoke<number[]>("agent_session_times", { sessionId }),
    /**
     * A part of a chat's lines with their times (PLAN-LIVE-VIEW step 2): the newest part, the part before line
     * `before`, or (`from`) every line from there on. `from` in the answer is the first line's place (0: nothing older).
     */
    page: (sessionId: string, at: { before?: number; limit?: number; from?: number } = {}) =>
      invoke<HistoryPage>("agent_session_page", { sessionId, ...at }),
    /**
     * Follows a chat live (PLAN-LIVE-VIEW step 3) under the window's own name for the watch, with its newest part
     * (or from line `from`) read after the watch began. A master from before names answers `{session, lines}` (all).
     */
    watch: (
      sessionId: string,
      watchId: string,
      at: { limit?: number; from?: number },
      onEvent: (e: AgentEvent) => void,
    ) => {
      const channel = new Channel<AgentEvent>();
      channel.onmessage = onEvent;
      return invoke<
        Partial<HistoryPage> & {
          session?: Session;
          lines?: string[];
          continuedBy?: Session;
          handover?: ChatHandover;
        }
      >("agent_watch", {
        sessionId,
        watchId,
        ...at,
        onEvent: channel,
      });
    },
    /** The sessions that changed a file, newest first (the project panel's Timeline). */
    fileHistory: (projectId: string, path: string) => invoke<FileTouch[]>("agent_file_history", { projectId, path }),
    start: (
      projectId: string,
      sessionId: string | null,
      prompt: string,
      model: string,
      mode: string,
      baseUrl: string,
      effort: string,
      onEvent: (e: AgentEvent) => void,
      lean = false,
      indexTools = false,
      browserTools = false,
      context: string | null = null,
      agent = "claude-code",
      setup: unknown = null,
      files: Attachment[] = [],
      /** The id of the project's unfinished copy: the session works in that copy (the check before a run). */
      inCopy: string | null = null,
      /** The window's watch of this chat (PLAN-LIVE-VIEW step 3): it does not get the message back. */
      watchId: string | null = null,
    ) => {
      const channel = new Channel<AgentEvent>();
      channel.onmessage = onEvent;
      return invoke<Session>("agent_start", {
        agent,
        setup,
        projectId,
        sessionId,
        prompt,
        model,
        mode,
        baseUrl: baseUrl.trim() || null,
        effort: effort || null,
        lean,
        indexTools,
        browserTools,
        context,
        files: files.length ? files : null,
        inCopy,
        watchId,
        via: "window",
        onEvent: channel,
      });
    },
    /** remember: "session" or "minutes" answers later requests of the same kind without asking (risky commands still ask). */
    respond: (sessionId: string, requestId: string, allow: boolean, remember = "") =>
      invoke<void>("agent_respond", { sessionId, requestId, allow, remember }),
    /** Answers an agent's question card: question text -> the answer (picked options and/or the user's own words). */
    answer: (sessionId: string, requestId: string, answers: Record<string, string>) =>
      invoke<void>("agent_respond", { sessionId, requestId, allow: true, remember: "", answers }),
    grants: (sessionId: string) => invoke<Grant[]>("agent_grants", { sessionId }),
    forgetGrants: (sessionId: string) => invoke<void>("agent_forget_grants", { sessionId }),
    stop: (sessionId: string) => invoke<void>("agent_stop", { sessionId }),
    /** Ends the turn and its command, keeps the session: a waiting message is read next (24r). */
    interrupt: (sessionId: string) => invoke<void>("agent_interrupt", { sessionId }),
    /** Ends the wait for a usage limit to reset; the chat then goes on only when you write. */
    cancelWait: (sessionId: string) => invoke<boolean>("agent_cancel_wait", { sessionId }),
    /** A project's secrets: only their names come back. */
    secretNames: (projectId: string) => invoke<string[]>("secrets_names", { projectId }),
    /** Where the project's machine keeps them: its credential store, or (a server) its environment. */
    secretStore: (projectId: string) => invoke<"store" | "environment">("secrets_store", { projectId }),
    /** mk1: what to add about where they are kept (a Mac: its secrets file, FileVault off); empty elsewhere. */
    secretNote: (projectId: string) => invoke<string>("secrets_note", { projectId }),
    setSecret: (projectId: string, name: string, value: string) =>
      invoke<void>("secrets_set", { projectId, name, value }),
    removeSecret: (projectId: string, name: string) => invoke<void>("secrets_remove", { projectId, name }),
    /** p2: another project's secret saved under `name` here; the value stays in the core. */
    copySecret: (projectId: string, name: string, fromProjectId: string, fromName: string) =>
      invoke<void>("secrets_copy", { projectId, name, fromProjectId, fromName }),
    /** Private details given during a plan's run, kept for that plan in the credential store. */
    planPrivate: (projectId: string, file: string) => invoke<string[]>("plan_private", { projectId, file }),
    planPrivateAdd: (projectId: string, file: string, text: string) =>
      invoke<void>("plan_private_add", { projectId, file, text }),
    planPrivateClear: (projectId: string, file: string) => invoke<void>("plan_private_clear", { projectId, file }),
    /** Changes a running session's model or mode now. */
    configure: (sessionId: string, change: { model?: string; mode?: string }) =>
      invoke<void>("agent_configure", { sessionId, model: change.model ?? null, mode: change.mode ?? null }),
    rename: (sessionId: string, title: string) => invoke<void>("agent_rename", { sessionId, title }),
    /** Records that a session goes on from an earlier one after a chat handover (24s). */
    link: (sessionId: string, from: string) => invoke<void>("agent_link", { sessionId, from }),
    handoverOff: (sessionId: string, off: boolean) => invoke<void>("agent_handover_off", { sessionId, off }),
    /** Hands the chat over now (the master runs it, step 59); `noteOnly`: a starred chat's note, kept to read first. */
    handover: (sessionId: string, noteOnly = false) => invoke<void>("agent_handover", { sessionId, noteOnly }),
    /** "Not now": no handover offer until the chat has grown a good deal more. */
    handoverNotNow: (sessionId: string) => invoke<void>("agent_handover_not_now", { sessionId }),
    /** A starred chat's kept note goes on in a new session with `message` (the owner's edit of it); null drops it. */
    handoverNote: (sessionId: string, note: string | null, message: string) =>
      invoke<void>("agent_handover_note", { sessionId, note, message, via: "window" }),
    /** Stars or unstars a chat (24s part 2). */
    saved: (sessionId: string, saved: boolean) => invoke<void>("agent_saved", { sessionId, saved }),
    remove: (sessionId: string) => invoke<void>("agent_delete", { sessionId }),
    /** Chat clean-up (24t): deletes chats not used for `days` days, keeping `keep`; gives back how many went. */
    cleanUp: (days: number, keep: string[]) => invoke<number>("agent_clean_up", { days, keep }),
  },
  browser: {
    /** The page the agent's browser tools are on in a session (null before they open one). */
    agentView: (sessionId: string) => invoke<AgentView | null>("browser_agent_view", { sessionId }),
    agentShot: (sessionId: string) => invoke<string>("browser_agent_shot", { sessionId }),
    /** A live picture of the session's test browser, on the session's machine (LM1); gives back the stream's id. */
    liveStart: (sessionId: string, onEvent: (e: LiveEvent) => void) => {
      const channel = new Channel<LiveEvent>();
      channel.onmessage = onEvent;
      return invoke<string>("browser_live_start", { sessionId, onEvent: channel });
    },
    /** The window has the last picture and still watches; the next one may come. */
    liveAck: (sessionId: string, id: string) => invoke<void>("browser_live_ack", { sessionId, id }),
    liveStop: (sessionId: string, id: string) => invoke<void>("browser_live_stop", { sessionId, id }),
    show: (url: string, width: number, height: number) =>
      invoke<InspectorShot>("inspector_show", { url, width, height }),
    scroll: (dy: number) => invoke<InspectorShot>("inspector_scroll", { dy }),
    pick: (x: number, y: number) => invoke<PickedElement>("inspector_pick", { x, y }),
    pageText: (url: string) => invoke<string>("inspector_page_text", { url }),
    close: () => invoke<void>("inspector_close"),
    /** A free port on this computer that reaches `port` on a master's localhost (migration M1c: the preview). */
    forward: (master: string, port: number) => invoke<number>("port_forward", { master, port }),
  },
  memory: {
    /** Entries for a project (and every project), or all with null; suggested ones too with `suggested`. */
    list: (project: string | null, suggested = false) => invoke<MemoryEntry[]>("memory_list", { project, suggested }),
    save: (entry: Partial<MemoryEntry> & Pick<MemoryEntry, "kind" | "title">) =>
      invoke<MemoryEntry>("memory_save", { entry }),
    remove: (id: string) => invoke<void>("memory_delete", { id }),
    /** With `count`, the entries are counted as given to an agent (not for a preview). */
    slice: (project: string | null, query: string, budget: number, count = false) =>
      invoke<MemorySlice>("memory_slice", { project, query, budget, count }),
    search: (project: string | null, query: string) => invoke<MemoryEntry[]>("memory_search", { project, query }),
    /** PM a: the owner's answer about a project, kept in This project at once (one entry per title). */
    keep: (project: string, title: string, body: string) =>
      invoke<MemoryEntry>("memory_keep", { project, title, body }),
    /** PM c: what the memory knows that applies to a project, one line per entry. */
    lines: (project: string) => invoke<string[]>("memory_lines", { project }),
  },
  checks: {
    run: (projectId: string, command: string, timeoutSecs: number) =>
      invoke<{ ok: boolean; exit_code: number | null; timed_out: boolean; duration_ms: number; output: string }>(
        "checks_run",
        { projectId, command, timeoutSecs },
      ),
  },
  index: {
    find: (projectId: string, query: string) =>
      invoke<{ path: string; name: string; kind: string; line: number; container: string | null }[]>("index_find", {
        projectId,
        query,
      }),
    outline: (projectId: string, path: string) =>
      invoke<{ name: string; kind: string; line: number; container: string | null }[]>("index_outline", {
        projectId,
        path,
      }),
  },
  usage: {
    since: (since: number) =>
      invoke<{ cost_usd: number; sessions: number; input_tokens: number; output_tokens: number }>("agent_usage_since", {
        since,
      }),
  },
  runs: {
    listAll: (limit: number) =>
      invoke<{ id: string; file: string; status: string; data: string; created_at: number; updated_at: number }[]>(
        "runs_list_all",
        { limit },
      ),
    save: (projectId: string, id: string, file: string, status: string, data: string) =>
      invoke<void>("runs_save", { projectId, id, file, status, data }),
    /** A project's newest runs; `file` and `limit` narrow them (an older master gives its last 50 of all files). */
    list: (projectId: string, at: { file?: string; limit?: number } = {}) =>
      invoke<{ id: string; file: string; status: string; data: string; created_at: number; updated_at: number }[]>(
        "runs_list",
        { projectId, ...at },
      ),
  },
  /** Plan runs in the core (24z R2d): the window starts them and sends the owner's asks; "jagnar-run" brings the view. */
  planRun: {
    start: (projectId: string, start: unknown) => invoke<void>("plan_run_start", { projectId, start }),
    finish: (projectId: string, start: unknown, level: "light" | "full") =>
      invoke<void>("plan_run_finish", { projectId, start, level }),
    state: (projectId: string) => invoke<RunView>("plan_run_state", { projectId }),
    active: () => invoke<string[]>("plan_run_active"),
    /** What run `runId` kept before it started (files, database), or null. */
    returnPoint: (projectId: string, runId: string) =>
      invoke<import("$lib/plan/returnPoint").ReturnPointInfo | null>("plan_run_return_point", { projectId, runId }),
    /** Copy-first: the copy's state ("working", "kept", "applied", "thrown"), or null. */
    copy: (projectId: string, copyId: string) =>
      invoke<{ copy: string; status: string; said: string; url: string } | null>("plan_run_copy", {
        projectId,
        copyId,
      }),
    /** The copy a run of this plan goes on in (its unfinished work), with the plan as it is there; null for a fresh run. */
    copyNext: (projectId: string, file: string) =>
      invoke<{ copyId: string; copy: string; url: string; said: string; plan: string; note: string } | null>(
        "plan_run_copy_next",
        {
          projectId,
          file,
        },
      ),
    copySize: (projectId: string) => invoke<{ files: number; bytes: number }>("plan_run_copy_size", { projectId }),
    copyApply: (projectId: string, copyId: string, runId: string) =>
      invoke<string>("plan_run_copy_apply", { projectId, copyId, runId }),
    copyThrow: (projectId: string, copyId: string) => invoke<string>("plan_run_copy_throw", { projectId, copyId }),
    /** Puts the project back as it was before run `runId`; without `force`, files changed after it are asked first. */
    rewind: (projectId: string, runId: string, force: boolean) =>
      invoke<import("$lib/plan/returnPoint").Rewound>("plan_run_rewind", { projectId, runId, force }),
    stop: (projectId: string) => invoke<void>("plan_run_stop", { projectId }),
    pause: (projectId: string) => invoke<void>("plan_run_pause", { projectId }),
    finishWithout: (projectId: string) => invoke<void>("plan_run_finish_without", { projectId }),
    answer: (projectId: string, step: string, choice: "go" | "skip" | "end", text: string) =>
      invoke<void>("plan_run_answer", { projectId, step, choice, text }),
    /** The owner typed into the running step's chat: the runner sorts it first. */
    message: (projectId: string, text: string) => invoke<void>("plan_run_message", { projectId, text }),
    /** Words for the step's agent as they are (the plan's private details), never sorted by a model. */
    tell: (projectId: string, text: string) => invoke<void>("plan_run_tell", { projectId, text }),
    /**
     * F54: words typed in a session of a finished run (a step's chat or the plan judge's) go to the plan's chat, read
     * by their meaning (a change becomes a card to confirm; a yes or no answers the card waiting). `routed` is false
     * when the session belongs to no plan that still exists: it stays a plain chat. With `stopped` (a step chat of a
     * run that stopped short) the plan agent routes only a plan change, or a yes or no to the card waiting; the step's
     * own words stay in its session (`routed` false).
     */
    sessionSay: (projectId: string, sessionId: string, text: string, stopped = false) =>
      invoke<{ routed: boolean; kind?: string; text?: string; plan?: string }>("plan_run_session_say", {
        projectId,
        sessionId,
        text,
        stopped,
      }),
    interrupt: (projectId: string) => invoke<void>("plan_run_interrupt", { projectId }),
    model: (projectId: string, model: string) => invoke<void>("plan_run_model", { projectId, model }),
    mode: (projectId: string, mode: string) => invoke<void>("plan_run_mode", { projectId, mode }),
    /** Y10 d7: what earlier checks in this project missed (told to the next check). */
    checkLessons: (projectId: string) => invoke<string[]>("plan_run_check_lessons", { projectId }),
    /**
     * Y10 d1-d5: the check's answer, settled in the core: what the steps need is tried on the machine (holds for what
     * is missing), and grants, eyes, the end check and promises are kept or written into the plan.
     */
    checkSettle: (
      projectId: string,
      file: string,
      answer: string,
      risky: Record<number, string>,
      mode: string,
      firstStep: string,
      apply: boolean,
    ) =>
      invoke<{ holds: { step: string; why: string; by: "you" | "default" }[]; notes: string[]; said: string[] }>(
        "plan_run_check_settle",
        { projectId, file, answer, risky, mode, firstStep, apply },
      ),
    /** Runner v2's start form for a plan file: `plan` false when the file is not a v2 plan (nothing to show). */
    startForm: (projectId: string, file: string, scope?: import("$lib/plan/startForm").StartScope) =>
      invoke<{ plan: boolean; form: import("$lib/plan/startForm").StartForm | null; needsRead?: boolean }>(
        "plan_run_start_form",
        {
          projectId,
          file,
          ...scope,
        },
      ),
    /** The plan's judge's question: it reads the plan and sets up its steps before the start form is made. */
    judgeReadPrompt: (projectId: string, file: string) =>
      invoke<string>("plan_run_judge_read_prompt", { projectId, file }),
    /** The judge's answer written into the plan's steps (parents, needs, checks, split parts). */
    judgeReadTake: (projectId: string, file: string, answer: string) =>
      invoke<{ steps: number; new_steps: number; checks: number; notes: string }>("plan_run_judge_read_take", {
        projectId,
        file,
        answer,
      }),
    /** The plan agent's question for the start form (the window asks it as it asks the check before a v1 run). */
    startFormPrompt: (projectId: string, file: string) =>
      invoke<string>("plan_run_start_form_prompt", { projectId, file }),
    /** The plan agent's answer, taken by the core as the form's proposals. */
    startFormPropose: (projectId: string, file: string, answer: string) =>
      invoke<import("$lib/plan/startForm").StartForm>("plan_run_start_form_propose", { projectId, file, answer }),
    /** The plan agent's question for the owner's message in the start form's chat (step 66). */
    startFormChatPrompt: (
      projectId: string,
      file: string,
      said: string,
      draft: import("$lib/plan/startForm").StartAnswer[] = [],
    ) => invoke<string>("plan_run_start_form_chat_prompt", { projectId, file, said, draft }),
    /** The plan agent's chat answer taken by the core: changes it proposes wait for the owner's yes in the chat. */
    startFormChat: (projectId: string, file: string, said: string, answer: string) =>
      invoke<import("$lib/plan/startForm").StartForm>("plan_run_start_form_chat", { projectId, file, said, answer }),
    /** The reader's question for the owner's own words on a choice about a step only he can do. */
    startFormModePrompt: (projectId: string, file: string, itemId: number, said: string) =>
      invoke<string>("plan_run_start_form_mode_prompt", { projectId, file, itemId, said }),
    /** The reader's answer taken: leave_open / skip / do_it, or null when it is unclear (the owner is asked again). */
    startFormMode: (answer: string) =>
      invoke<{ mode: "leave_open" | "skip" | "do_it" | null }>("plan_run_start_form_mode", { answer }),
    /** Signs the form once; a given secret's value goes to the credential store only. */
    startFormSign: (
      projectId: string,
      file: string,
      answers: import("$lib/plan/startForm").StartAnswer[],
      scope?: import("$lib/plan/startForm").StartScope,
    ) =>
      invoke<import("$lib/plan/startForm").StartForm>("plan_run_start_form_sign", {
        projectId,
        file,
        answers,
        ...scope,
      }),
    /** Runner v2's run screen for a plan file: doing now, waiting for, spend per step. `plan` false: not a v2 plan. */
    v2Screen: (projectId: string, file: string) =>
      invoke<{ plan: boolean; screen: import("$lib/plan/runScreen").RunScreen | null }>("plan_run_v2_screen", {
        projectId,
        file,
      }),
    /** Takes back a remembered owner decision (the owner confirmed it on the run screen). */
    v2Forget: (projectId: string, file: string, id: number) =>
      invoke<{ takenBack: string }>("plan_run_v2_forget", { projectId, file, id }),
    /** The owner's own word on a step of a v2 plan: "again" opens a step set aside, "skip" leaves one. The run's rows
     * change and the plan file is written again from them. */
    v2Step: (projectId: string, file: string, number: string, act: "again" | "skip" | "done") =>
      invoke<{ said: string }>("plan_run_v2_step", { projectId, file, number, act }),
    /** The owner overturns a question the plan's judge settled alone (`entry`) with their own words; a step at work
     * hears it at once (`told`). */
    v2Overturn: (projectId: string, file: string, entry: number, words: string) =>
      invoke<{ instruction: string; told: boolean }>("plan_run_v2_overturn", { projectId, file, entry, words }),
    /** Runner v2's timeline lines after `after` (0: from the start) and before `before`; a page size only if given. */
    v2Timeline: (projectId: string, file: string, after = 0, before?: number, size?: number) =>
      invoke<import("$lib/plan/runScreen").TimelinePage>("plan_run_v2_timeline", {
        projectId,
        file,
        after,
        before,
        size,
      }),
    /**
     * PLAN-JUDGE-CHAT step 5: the owner's words to the plan's judge (its tab), while the plan runs or after it ended.
     * `kind`: talk / saved / told / asked / card / applied / left / ask. `lastId`: the plan's newest timeline id. The
     * run watch (`plan_run_watch`) also gets `{kind: "judge", planId, lastId}` after each turn.
     */
    judgeSay: (projectId: string, planId: number, words: string) =>
      invoke<{ kind: string; text: string; planId: number; lastId: number }>("plan_judge_say", {
        projectId,
        planId,
        words,
      }),
    /** The judge tab's lines after timeline id `after` (0: all), oldest first: judge-level lines only. */
    judgeTimeline: (projectId: string, planId: number, after = 0) =>
      invoke<JudgePage>("plan_judge_timeline", { projectId, planId, after }),
    /** Runner v2's end report of the plan's newest run (or `runId`). `plan` false: not a v2 plan; `report` null: no run yet. */
    v2Report: (projectId: string, file: string, runId?: string) =>
      invoke<{ plan: boolean; report: import("$lib/plan/runReport").RunReport | null }>("plan_run_v2_report", {
        projectId,
        file,
        runId,
      }),
    /** The owner's end choice for the run (apply the copy, open a PR, keep); written into the run's timeline. */
    v2End: (projectId: string, file: string, choice: "apply" | "pr" | "keep", runId?: string) =>
      invoke<import("$lib/plan/runReport").Chosen>("plan_run_v2_end", { projectId, file, choice, runId }),
    /** The small model's question for the run's retro; null when the run has had its retro. */
    v2RetroPrompt: (projectId: string, file: string, runId?: string) =>
      invoke<{ prompt: string | null }>("plan_run_v2_retro_prompt", { projectId, file, runId }),
    /** The run's retro, once per run, with the model's answer (null: no model answered; `by` says who did or why not). */
    v2Retro: (projectId: string, file: string, answer: string | null, by: string, runId?: string) =>
      invoke<import("$lib/plan/runReport").Retro>("plan_run_v2_retro", { projectId, file, answer, by, runId }),
  },
  agentConfig: {
    list: (provider: string, projectId: string | null) =>
      invoke<AgentConfigFile[]>("agent_config_list", { provider, projectId }),
    read: (provider: string, id: string, projectId: string | null) =>
      invoke<FileContent>("agent_config_read", { provider, id, projectId }),
    write: (provider: string, id: string, projectId: string | null, text: string, expectedHash: string | null) =>
      invoke<string>("agent_config_write", { provider, id, projectId, text, expectedHash }),
  },
};

/** One line of a plan's judge tab (plan/v2/judgechat.rs `Line`). */
export interface JudgeLine {
  id: number;
  /** Seconds. */
  at: number;
  kind: "step_started" | "step_done" | "blocked" | "asked" | "told" | "rule_saved" | "change" | "question" | "chat";
  /** blocked: blocked / settled; asked: asked / answered; told: told / replied / which; rule_saved: saved /
   * passed_on; change: proposed / confirmed / declined / settled / superseded; question: open / answered; chat:
   * owner / judge. */
  state: string;
  step: string | null;
  text: string;
  /** A question's Inbox item. */
  itemId: string | null;
}

export interface JudgePage {
  lines: JudgeLine[];
  /** Ask for lines after this next. */
  lastId: number;
}
