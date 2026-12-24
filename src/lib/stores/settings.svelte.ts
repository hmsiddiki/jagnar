/**
 * User preferences (24z3 Part A3): the Settings page is the shown machine's, kept in that machine's database
 * (settings_get / settings_set, one value per top-level key). The window keeps its own things (its sign-in, and a
 * copy of This PC's server list, which This PC keeps in its database since M3a: masters.svelte.ts) and a copy of This
 * PC's settings in local storage, so it starts at once with them.
 */
import { Channel } from "@tauri-apps/api/core";
import { callOn, callThisPc, onThisPcLinkEnd, shownMachine } from "$lib/remote";
import { DEFAULT_TEAM, parseTeam } from "$lib/core/decider";
import { PROVIDERS, providerById } from "$lib/agents/providers";
import { own } from "$lib/agents/ownModels.svelte";

const KEY = "jagnar.settings.v1";

/**
 * Settings that stay with the window, never kept among a machine's settings (settings.rs refuses them too). The server
 * list is kept by This PC in its own table (servers.rs), not with its settings.
 */
export const WINDOW_KEYS = ["masters", "account"] as const;
const isWindowKey = (k: string) => (WINDOW_KEYS as readonly string[]).includes(k);

type Values = Record<string, unknown>;

/** The keys of a settings object a machine keeps. */
export function machinePart(v: Values): Values {
  return Object.fromEntries(Object.entries(v).filter(([k]) => !isWindowKey(k)));
}

/** The keys whose value differs between two settings objects (a machine's keys only). */
export function changedKeys(before: Values, after: Values): Values {
  const out: Values = {};
  for (const k of new Set([...Object.keys(before), ...Object.keys(after)])) {
    if (isWindowKey(k)) continue;
    if (JSON.stringify(before[k]) !== JSON.stringify(after[k])) out[k] = after[k] ?? null;
  }
  return out;
}

function readLocal(): Values {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? "null");
    return v && typeof v === "object" && !Array.isArray(v) ? (v as Values) : {};
  } catch {
    return {};
  }
}

/** Per-agent choices; anything left empty falls back to the agent's own default. */
export interface AgentSettings {
  model: string;
  mode: string;
  effort: string;
  /** Address the agent talks to instead of its own (a proxy). Empty: the agent's own setting. */
  baseUrl: string;
  /** Give the agent Jagnar's code-index tools (find a definition, outline a file, read some lines). */
  indexTools: boolean;
  /** Give the agent Jagnar's test browser (open a page, read it, click, type, errors; screenshots on request). */
  browserTools: boolean;
}

export interface Settings {
  /** Editor tabs belong to a project and are swapped when the project changes. */
  tabsFollowProject: boolean;
  defaultShell: string;
  explorerWidth: number;
  explorerVisible: boolean;
  /** AI features (agent pane, sessions, plan runs). Off: Jagnar is a plain code editor. */
  ai: boolean;
  /** The agent new sessions use. */
  agent: string;
  /** O3: Jagnar's built-in compression (owner: off until proven). "off": none (Claude Code goes where its own
   * settings send it, e.g. Headroom); "free": Jagnar's own agent only; "all": every model, Claude Code too (no Headroom). */
  compression: "off" | "free" | "all";
  agents: Record<string, AgentSettings>;
  /** Monthly limit for all agent work, in US dollars; 0 means none. */
  monthlyBudgetUsd: number;
  /** M5b: "Don't ask again" on the offer to start Jagnar with the computer after a shutdown cut a run off. */
  startOfferOff: boolean;
  /** The run questions' chat reads its lines out loud (the speaker button in Before the run and the Inbox). */
  readRunQuestions: boolean;
  /** Plan runs go to runner v2 (on by default since PLAN-RUNNER-V2 step 33); false: the old runner, kept one release.
   * The machine's own key, read by its core. */
  runner_v2: boolean;
  /** Runner v2 step 51: the plan's judge asks to keep how the owner decides once they decided the same thing in this
   * many plans of a project (2 to 20). The machine's own key, read by its core. */
  judge_learn_after: number;
  /** Questions in the Inbox read themselves aloud (the one in view), owner 2026-12-03; off by default. */
  readInboxQuestions: boolean;
  /** T2: a reminder that comes is said aloud on This PC (needs the voice assistant on); on by default. */
  readReminders: boolean;
  /** PLAN-ASSISTANT 6c: the assistant shows as a layer over the right side (on by default) or not at all. */
  assistantLayer: boolean;
  /** PLAN-ASSISTANT 6c: the answer to "Move to the other screen?" (asked once with 2+ monitors): "", "yes" or "no". */
  assistantOtherScreen: "" | "yes" | "no";
  /** Live mode (PLAN-LIVE-MODE step 6): who speaks ("" = Jagnar's own voice, or a Gemini Live voice's name) and the
   * Gemini Live model ("" = Jagnar's default). */
  liveVoice: string;
  liveModel: string;
  /** Owner 2026-12-22: the big face becomes the floating head while other apps hide Jagnar's window, and comes back
   * when the user does: "busy" only while it talks, listens or works (or a plan runs), "always", or "off". */
  assistantAutoFloat: "busy" | "always" | "off";
  /** O1-S: this machine's answer to "Set up like another device?": "" not asked yet, "no", or "done". */
  setupOffer: "" | "no" | "done";
  /** Per project: job type -> model to start steps of that kind on. */
  rules: Record<string, Record<string, string>>;
  /** Give agents the relevant part of the user's memory with their work (Milestone 17). */
  memoryContext: boolean;
  /** At most this many characters of memory per request (about a quarter as many tokens). */
  memoryBudget: number;
  /** Servers running Jagnar without a window, reached over SSH (Milestone 16). */
  masters: MasterSettings[];
  /** Where the encrypted copy of the memory is kept (Milestone 18). */
  memoryDisk: MemoryDiskSettings;
  /** Letting this computer be reached through a relay (Milestone 20). */
  remoteAccess: { enabled: boolean; relay: string; name: string };
  /** Signed in to the central Jagnar account (Milestone 19); the sign-in itself is kept in the credential store. */
  account: { signedIn: boolean };
  /** Jagnar's own agent (Milestone 24): where models are reached and the ones to use, best first. */
  /** local: false = free models online only (OpenRouter, OmniRoute); nothing is installed, loaded or started here. */
  /** omniAssist: Jagnar runs OmniRoute for the user (connections, sign-ins, combo); off for those who use its panel. */
  brain: { providers: ModelProvider[]; models: OwnModel[]; local: boolean; omniAssist: boolean };
  /** How the team works: who decides, who works (24b). */
  team: import("$lib/core/decider").TeamSettings;
  /** How long "Allow for N minutes" lasts on Jagnar's own agent's approval cards (1–240). */
  approveMinutes: number;
  /** How Jagnar looks (15h): the editor's font size (px), the size of the whole interface (%), the minimap (15i). */
  appearance: { editorFontSize: number; uiScale: number; minimap: boolean };
  /** Start with Jagnar: commands started hidden when Jagnar starts (a Headroom proxy, for example). */
  startup: StartupItem[];
  /** Updates (1b): off, a newer version waits for the user's click in the status bar before it downloads. */
  updates: { autoDownload: boolean; claudeAuto?: boolean };
  /**
   * Language servers (15i): servers turned off, servers not to offer again, minutes unused before one stops, whether
   * Ctrl+S formats the file through its server first, and an Xdebug file loaded for PHP debug runs only ("" for none).
   */
  languages: {
    off: string[];
    never: string[];
    idleMinutes: number;
    formatOnSave: boolean;
    xdebugFile: string;
    /** This machine keeps all coding tools off (a small machine; migration M1). */
    toolsOff: boolean;
  };
  /**
   * Chat handover (24s): past `limit` tokens of context (0 = never) a chat goes on in a new session that starts from
   * a handover note. ask: a bar asks first; auto: it happens by itself; off: never.
   */
  chatHandover: { when: "ask" | "auto" | "off"; limit: number };
  /** Project index for chats (lanes plan step 5a): chats read index slices, and the handover note stays short. Off by default. */
  projectIndexChats: boolean;
  /** Chat clean-up (24t): chats not opened for this many days are deleted at start-up (0 = off). */
  chatCleanupDays: 0 | 30 | 60 | 90;
  /**
   * Desktop notifications of new Inbox items (24u part 4, session B): on or off, which items, several together told as
   * one, and quiet hours (minutes after midnight, local time). The Inbox keeps every item whatever is shown.
   */
  notifications: NotifySettings;
  /**
   * OmniRoute connections the owner wants no warnings about (15f), on this machine (24z3 D5: its core's watch reads
   * them; they stay in OmniRoute either way).
   */
  omniMuted: string[];
}

export interface NotifySettings {
  desktop: boolean;
  what: "questions" | "problems" | "all";
  bundle: boolean;
  quiet: boolean;
  quietFrom: number;
  quietTo: number;
  /** A chat waiting for the owner while another app is in front: bring Jagnar forward, only notify, or nothing. */
  chatPrompts: "forward" | "notify" | "off";
}

export const DEFAULT_NOTIFICATIONS: NotifySettings = {
  desktop: true,
  what: "problems",
  bundle: true,
  quiet: false,
  quietFrom: 22 * 60,
  quietTo: 7 * 60,
  chatPrompts: "forward",
};

/** Reads stored notification settings; anything odd falls back to its default. */
export function parseNotifications(raw: unknown): NotifySettings {
  const r = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  const d = DEFAULT_NOTIFICATIONS;
  const minute = (v: unknown, def: number) =>
    typeof v === "number" && Number.isFinite(v) ? Math.min(1439, Math.max(0, Math.round(v))) : def;
  return {
    desktop: typeof r.desktop === "boolean" ? r.desktop : d.desktop,
    what: r.what === "questions" || r.what === "all" ? r.what : "problems",
    bundle: typeof r.bundle === "boolean" ? r.bundle : d.bundle,
    quiet: r.quiet === true,
    quietFrom: minute(r.quietFrom, d.quietFrom),
    quietTo: minute(r.quietTo, d.quietTo),
    chatPrompts: r.chatPrompts === "notify" || r.chatPrompts === "off" ? r.chatPrompts : "forward",
  };
}

/** Default context size at which a chat offers a handover (24s). */
export const CHAT_HANDOVER_LIMIT = 150_000;

/** A command Jagnar starts with itself (hidden), and the address that answers once it runs. */
export interface StartupItem {
  id: string;
  name: string;
  command: string;
  /** host:port, for example 127.0.0.1:8787; empty: no check. */
  waitFor: string;
  enabled: boolean;
}

export type ModelProviderKind = "ollama" | "openai" | "openrouter";

/** A place models are reached. Its key (if any) is kept in the credential store, never here. */
export interface ModelProvider {
  id: string;
  name: string;
  kind: ModelProviderKind;
  url: string;
  /** A server on this computer: the command that starts it (llama.cpp, LM Studio, vLLM…), run when it does not answer. */
  start?: string;
  /** The key is on a paid plan (owner 2026-12-03): its free-tier models cost money then, so none is marked free. */
  plan?: "paid";
}

export interface OwnModel {
  /** provider id / model name */
  id: string;
  label: string;
  local: boolean;
  free: boolean;
  context: number;
}

export const DEFAULT_MODEL_PROVIDERS: ModelProvider[] = [
  { id: "ollama", name: "Ollama (this computer)", kind: "ollama", url: "http://127.0.0.1:11434" },
  { id: "openrouter", name: "OpenRouter", kind: "openrouter", url: "https://openrouter.ai/api/v1" },
  { id: "omniroute", name: "OmniRoute", kind: "openai", url: "http://localhost:20128/v1" },
  // Popular free tiers, connected directly without OmniRoute (owner 2026-12-02): OpenAI-compatible, a key each.
  { id: "groq", name: "Groq", kind: "openai", url: "https://api.groq.com/openai/v1" },
  { id: "nvidia", name: "NVIDIA NIM", kind: "openai", url: "https://integrate.api.nvidia.com/v1" },
  // Workers AI (PLAN-VOICE-HANDS 11): the address carries the account ID, filled in from the card's Account ID field.
  {
    id: "cloudflare",
    name: "Cloudflare Workers AI",
    kind: "openai",
    url: "https://api.cloudflare.com/client/v4/accounts/ACCOUNT_ID/ai/v1",
  },
  {
    id: "gemini",
    name: "Google Gemini (AI Studio)",
    kind: "openai",
    url: "https://generativelanguage.googleapis.com/v1beta/openai",
  },
];

export interface MemoryDiskSettings {
  /**
   * "off": this machine only; "account": the Jagnar account (O1-M, sealed with the account's memory key, nothing to
   * type); "folder": a folder (a cloud drive's folder works); "server": a folder on a server.
   */
  mode: "off" | "account" | "folder" | "server";
  folder: string;
  /** A server from Servers (its SSH address and key are used). */
  server: string;
  serverDir: string;
  /** Sync at start-up, shortly after changes and every 10 minutes (the machine itself, 24z3 D6). */
  auto: boolean;
  /** The chosen server's SSH address and key, written in so the machine finds its disk with no window (24z3 D6). */
  target: string;
  identity: string;
}

export interface MasterSettings {
  id: string;
  /** Shown exactly as typed; empty until the machine says its own computer name (filled in on connect). */
  name: string;
  /** Its colour in the switcher and the status bar (machineNames.ts); picked on the first connect. */
  color?: string;
  /** The machine's lasting id, from its hello: adding the same computer twice is refused. */
  machineId?: string;
  /** SSH address: user@host, a host name or an alias from the SSH config; "local" for the master on this PC. */
  target: string;
  /** The master program on the server. */
  program: string;
  /** SSH key file for this server (empty: SSH's own defaults and config). */
  identity: string;
  /** Connect when Jagnar starts. */
  autoConnect: boolean;
  /** Reached through the relay (Milestone 20) instead of SSH: the relay and the pairing (its key is in the credential store). */
  relay?: { url: string; masterId: string; pairing: string };
  /**
   * PLAN-ACCOUNT-DEVICES 5/6 (target "account"): one of your devices reached through the relay by its own device keys,
   * with no pairing; `device` is its id on the account. This PC's master keeps the entry when the device is opened.
   */
  account?: { device: string };
}

const DEFAULTS: Settings = {
  tabsFollowProject: true,
  defaultShell: "",
  explorerWidth: 240,
  explorerVisible: true,
  ai: true,
  agent: PROVIDERS[0].id,
  compression: "off",
  agents: {},
  monthlyBudgetUsd: 0,
  startOfferOff: false,
  readRunQuestions: false,
  runner_v2: true,
  judge_learn_after: 3,
  readInboxQuestions: false,
  readReminders: true,
  assistantLayer: true,
  assistantOtherScreen: "",
  liveVoice: "",
  liveModel: "",
  assistantAutoFloat: "busy",
  setupOffer: "",
  rules: {},
  masters: [],
  memoryContext: true,
  memoryBudget: 1500,
  memoryDisk: {
    mode: "off",
    folder: "",
    server: "",
    serverDir: "~/.jagnar-memory",
    auto: true,
    target: "",
    identity: "",
  },
  account: { signedIn: false },
  remoteAccess: { enabled: false, relay: "", name: "" },
  brain: { providers: DEFAULT_MODEL_PROVIDERS, models: [], local: true, omniAssist: true },
  approveMinutes: 10,
  appearance: { editorFontSize: 13, uiScale: 100, minimap: false },
  updates: { autoDownload: false },
  languages: { off: [], never: [], idleMinutes: 10, formatOnSave: false, xdebugFile: "", toolsOff: false },
  chatHandover: { when: "ask", limit: CHAT_HANDOVER_LIMIT },
  projectIndexChats: false,
  chatCleanupDays: 60,
  notifications: DEFAULT_NOTIFICATIONS,
  startup: [],
  omniMuted: [],
  team: DEFAULT_TEAM,
};

function cleanAgent(providerId: string, raw: unknown): AgentSettings {
  const p = providerById(providerId);
  const r = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  const str = (v: unknown) => (typeof v === "string" ? v.trim() : "");
  const model = str(r.model);
  const mode = str(r.mode);
  const effort = str(r.effort);
  return {
    model: model && !/\s/.test(model) ? model.slice(0, 160) : p.defaultModel,
    mode: p.modes.some((m) => m.id === mode) ? mode : p.defaultMode,
    effort: p.efforts.includes(effort) ? effort : p.defaultEffort,
    baseUrl: str(r.baseUrl).slice(0, 300),
    indexTools: typeof r.indexTools === "boolean" ? r.indexTools : true,
    browserTools: typeof r.browserTools === "boolean" ? r.browserTools : true,
  };
}

export function parseSettings(json: string | null): Settings {
  let raw: Record<string, unknown> = {};
  try {
    const parsed = json ? JSON.parse(json) : null;
    if (parsed && typeof parsed === "object") raw = parsed as Record<string, unknown>;
  } catch {
    raw = {};
  }
  // Lists filled below get their own arrays: pushing into DEFAULTS' would share them between every parse.
  const s: Settings = { ...DEFAULTS, agents: {}, rules: {}, masters: [], startup: [], omniMuted: [] };
  const disk = raw.memoryDisk && typeof raw.memoryDisk === "object" ? (raw.memoryDisk as Record<string, unknown>) : {};
  const text = (v: unknown, max: number) => (typeof v === "string" ? v.trim().slice(0, max) : "");
  s.memoryDisk = {
    mode: disk.mode === "folder" || disk.mode === "server" || disk.mode === "account" ? disk.mode : "off",
    folder: text(disk.folder, 500),
    server: text(disk.server, 60),
    serverDir: text(disk.serverDir, 300) || "~/.jagnar-memory",
    auto: disk.auto !== false,
    target: text(disk.target, 300),
    identity: text(disk.identity, 500),
  };
  const acct = raw.account && typeof raw.account === "object" ? (raw.account as Record<string, unknown>) : {};
  s.account = { signedIn: acct.signedIn === true };
  const ra =
    raw.remoteAccess && typeof raw.remoteAccess === "object" ? (raw.remoteAccess as Record<string, unknown>) : {};
  s.remoteAccess = { enabled: ra.enabled === true, relay: text(ra.relay, 300), name: text(ra.name, 60) };
  s.brain = parseBrain(raw.brain);
  s.team = parseTeam(raw.team);
  s.approveMinutes =
    typeof raw.approveMinutes === "number" && Number.isFinite(raw.approveMinutes)
      ? Math.min(240, Math.max(1, Math.round(raw.approveMinutes)))
      : 10;
  {
    const ap = raw.appearance && typeof raw.appearance === "object" ? (raw.appearance as Record<string, unknown>) : {};
    const n = (v: unknown, d: number, lo: number, hi: number) =>
      typeof v === "number" && Number.isFinite(v) ? Math.min(hi, Math.max(lo, Math.round(v))) : d;
    s.appearance = {
      editorFontSize: n(ap.editorFontSize, 13, 10, 24),
      uiScale: n(ap.uiScale, 100, 80, 150),
      minimap: ap.minimap === true,
    };
  }
  {
    const up = raw.updates && typeof raw.updates === "object" ? (raw.updates as Record<string, unknown>) : {};
    s.updates = { autoDownload: up.autoDownload === true, claudeAuto: up.claudeAuto === true };
  }
  {
    const lg = raw.languages && typeof raw.languages === "object" ? (raw.languages as Record<string, unknown>) : {};
    const ids = (v: unknown) =>
      Array.isArray(v) ? [...new Set(v.filter((x): x is string => typeof x === "string" && x.length < 40))] : [];
    const idle = typeof lg.idleMinutes === "number" && Number.isFinite(lg.idleMinutes) ? lg.idleMinutes : 10;
    s.languages = {
      off: ids(lg.off),
      never: ids(lg.never),
      idleMinutes: Math.min(240, Math.max(1, Math.round(idle))),
      formatOnSave: lg.formatOnSave === true,
      xdebugFile: typeof lg.xdebugFile === "string" ? lg.xdebugFile.trim().slice(0, 1000) : "",
      toolsOff: lg.toolsOff === true,
    };
  }
  {
    const h =
      raw.chatHandover && typeof raw.chatHandover === "object" ? (raw.chatHandover as Record<string, unknown>) : {};
    const limit = typeof h.limit === "number" && Number.isFinite(h.limit) ? h.limit : CHAT_HANDOVER_LIMIT;
    s.chatHandover = {
      when: h.when === "auto" || h.when === "off" ? h.when : "ask",
      limit: Math.min(1_000_000, Math.max(0, Math.round(limit))),
    };
  }
  s.projectIndexChats = raw.projectIndexChats === true;
  s.chatCleanupDays = ([0, 30, 60, 90] as const).find((d) => d === raw.chatCleanupDays) ?? 60;
  s.notifications = parseNotifications(raw.notifications);
  if (Array.isArray(raw.omniMuted))
    s.omniMuted = [...new Set((raw.omniMuted as unknown[]).filter((x): x is string => typeof x === "string" && !!x))];
  if (Array.isArray(raw.startup))
    for (const it of raw.startup as Record<string, unknown>[]) {
      const str = (v: unknown) => (typeof v === "string" ? v.trim() : "");
      if (!it || typeof it !== "object" || !str(it.id) || !str(it.command)) continue;
      s.startup.push({
        id: str(it.id),
        name: str(it.name) || str(it.command).split(" ")[0],
        command: str(it.command),
        waitFor: str(it.waitFor),
        enabled: it.enabled !== false,
      });
    }
  if (Array.isArray(raw.masters))
    for (const m of raw.masters as Record<string, unknown>[]) {
      const str = (v: unknown) => (typeof v === "string" ? v.trim() : "");
      if (!m || typeof m !== "object" || !str(m.id) || !str(m.target)) continue;
      s.masters.push({
        id: str(m.id).slice(0, 60),
        // Empty until the machine says its computer name (masters.svelte.ts fills it in on connect).
        name: str(m.name).slice(0, 60),
        ...(/^#[0-9a-f]{6}$/i.test(str(m.color)) ? { color: str(m.color) } : {}),
        ...(str(m.machineId) ? { machineId: str(m.machineId).slice(0, 64) } : {}),
        target: str(m.target).slice(0, 200),
        program: str(m.program).slice(0, 300) || "jagnar-master",
        identity: str(m.identity).slice(0, 400),
        autoConnect: m.autoConnect === true,
        ...(m.relay && typeof m.relay === "object"
          ? (() => {
              const r = m.relay as Record<string, unknown>;
              return {
                relay: {
                  url: str(r.url).slice(0, 300),
                  masterId: str(r.masterId).slice(0, 64),
                  pairing: str(r.pairing).slice(0, 64),
                },
              };
            })()
          : {}),
        ...(m.account && typeof m.account === "object" && str((m.account as Record<string, unknown>).device)
          ? { account: { device: str((m.account as Record<string, unknown>).device).slice(0, 64) } }
          : {}),
      });
    }
  if (typeof raw.startOfferOff === "boolean") s.startOfferOff = raw.startOfferOff;
  if (typeof raw.readRunQuestions === "boolean") s.readRunQuestions = raw.readRunQuestions;
  if (typeof raw.runner_v2 === "boolean") s.runner_v2 = raw.runner_v2;
  if (typeof raw.judge_learn_after === "number" && Number.isFinite(raw.judge_learn_after))
    s.judge_learn_after = Math.min(20, Math.max(2, Math.round(raw.judge_learn_after)));
  if (typeof raw.readInboxQuestions === "boolean") s.readInboxQuestions = raw.readInboxQuestions;
  if (typeof raw.readReminders === "boolean") s.readReminders = raw.readReminders;
  // 6c: the old "panel opens on the Assistant tab" switched off means the assistant was not wanted in sight.
  if (typeof raw.assistantLayer === "boolean") s.assistantLayer = raw.assistantLayer;
  else if (raw.assistantTabFirst === false) s.assistantLayer = false;
  if (raw.assistantOtherScreen === "yes" || raw.assistantOtherScreen === "no")
    s.assistantOtherScreen = raw.assistantOtherScreen;
  if (typeof raw.liveVoice === "string") s.liveVoice = raw.liveVoice;
  if (typeof raw.liveModel === "string") s.liveModel = raw.liveModel.trim();
  if (raw.assistantAutoFloat === "always" || raw.assistantAutoFloat === "off" || raw.assistantAutoFloat === "busy")
    s.assistantAutoFloat = raw.assistantAutoFloat;
  if (raw.setupOffer === "no" || raw.setupOffer === "done") s.setupOffer = raw.setupOffer;
  if (typeof raw.monthlyBudgetUsd === "number" && Number.isFinite(raw.monthlyBudgetUsd))
    s.monthlyBudgetUsd = Math.min(100000, Math.max(0, raw.monthlyBudgetUsd));
  if (raw.rules && typeof raw.rules === "object")
    for (const [project, r] of Object.entries(raw.rules as Record<string, unknown>)) {
      if (!r || typeof r !== "object") continue;
      const clean: Record<string, string> = {};
      for (const [type, model] of Object.entries(r as Record<string, unknown>))
        if (typeof model === "string" && model.trim() && !/\s/.test(model.trim())) clean[type] = model.trim();
      if (Object.keys(clean).length) s.rules[project] = clean;
    }
  if (typeof raw.tabsFollowProject === "boolean") s.tabsFollowProject = raw.tabsFollowProject;
  if (typeof raw.defaultShell === "string") s.defaultShell = raw.defaultShell;
  // 0.1.50 stored "builtin" for every model; its other values are off now.
  if (raw.compression === "free" || raw.compression === "all") s.compression = raw.compression;
  else if (raw.compression === "builtin") s.compression = "all";
  if (typeof raw.explorerWidth === "number" && Number.isFinite(raw.explorerWidth))
    s.explorerWidth = Math.min(520, Math.max(160, Math.round(raw.explorerWidth)));
  if (typeof raw.explorerVisible === "boolean") s.explorerVisible = raw.explorerVisible;
  if (typeof raw.ai === "boolean") s.ai = raw.ai;
  if (typeof raw.memoryContext === "boolean") s.memoryContext = raw.memoryContext;
  if (typeof raw.memoryBudget === "number" && Number.isFinite(raw.memoryBudget))
    s.memoryBudget = Math.min(8000, Math.max(300, Math.round(raw.memoryBudget)));
  if (typeof raw.agent === "string" && PROVIDERS.some((p) => p.id === raw.agent)) s.agent = raw.agent;

  const agents = raw.agents && typeof raw.agents === "object" ? (raw.agents as Record<string, unknown>) : {};
  for (const p of PROVIDERS) {
    // Settings saved before agents had their own section are carried over to the first agent.
    const legacy =
      p.id === PROVIDERS[0].id && !(p.id in agents)
        ? { model: raw.defaultModel, mode: raw.defaultMode, baseUrl: raw.agentBaseUrl }
        : undefined;
    s.agents[p.id] = cleanAgent(p.id, agents[p.id] ?? legacy);
  }
  return s;
}

/** Jagnar's own agent's providers and models, checked: ids of letters, digits and dashes, http(s) addresses, models
 * that belong to a provider. */
export function parseBrain(raw: unknown): Settings["brain"] {
  const b = raw && typeof raw === "object" ? (raw as Record<string, unknown>) : {};
  const text = (v: unknown, max: number) => (typeof v === "string" ? v.trim().slice(0, max) : "");
  const providers: ModelProvider[] = [];
  const list = Array.isArray(b.providers) ? (b.providers as Record<string, unknown>[]) : DEFAULT_MODEL_PROVIDERS;
  for (const p of list) {
    if (!p || typeof p !== "object") continue;
    const id = text(p.id, 32);
    const url = text(p.url, 300);
    const kind = p.kind === "ollama" || p.kind === "openrouter" ? p.kind : "openai";
    if (!/^[A-Za-z0-9_-]+$/.test(id) || !/^https?:\/\/\S+$/.test(url) || providers.some((x) => x.id === id)) continue;
    const start = text(p.start, 500).replace(/[\r\n]+/g, " ");
    providers.push({
      id,
      name: text(p.name, 60) || id,
      kind,
      url,
      ...(start ? { start } : {}),
      ...(p.plan === "paid" ? { plan: "paid" as const } : {}),
    });
  }
  const models: OwnModel[] = [];
  for (const m of Array.isArray(b.models) ? (b.models as Record<string, unknown>[]) : []) {
    if (!m || typeof m !== "object") continue;
    const id = text(m.id, 160);
    if (!id || /\s/.test(id) || models.some((x) => x.id === id)) continue;
    if (!providers.some((p) => id.startsWith(`${p.id}/`))) continue;
    models.push({
      id,
      label: text(m.label, 80) || id,
      local: m.local === true,
      free: m.free === true,
      context: typeof m.context === "number" && Number.isFinite(m.context) ? Math.max(0, Math.round(m.context)) : 0,
    });
  }
  // Built-in providers added in a later version join a saved list that does not have them yet (the same id is
  // never added twice; one the user set up under that id stays as it is).
  for (const d of DEFAULT_MODEL_PROVIDERS) if (!providers.some((p) => p.id === d.id)) providers.push(d);
  return { providers, models, local: b.local !== false, omniAssist: b.omniAssist !== false };
}

/** A machine's settings call: null is This PC. */
function call<T>(machine: string | null, cmd: string, args: Values = {}): Promise<T> {
  return callOn<T>(machine, cmd, args);
}

class SettingsStore {
  value = $state<Settings>(parseSettings(null));
  /** The machine the shown settings are of: null is This PC. */
  machine = $state<string | null>(null);
  /** A machine's settings could not be read or kept (said on the Settings page). */
  error = $state("");
  /** The machine's settings were read: until then changes are only kept in the window, then sent. */
  #read = false;
  #unsent: Values = {};
  #loads = 0;
  /** Changes go to the machine one after another, in the order they were made. */
  #queue: Promise<unknown> = Promise.resolve();
  /** Keys this window sent that the machine has not confirmed: their echoes from the stream are not taken as news. */
  #inflight = new Map<string, number>();

  /** Starts with the window's copy of This PC's settings (at once, before the database answers). */
  load(): void {
    this.value = parseSettings(localStorage.getItem(KEY));
    this.#sync();
  }

  /**
   * Reads the shown machine's settings from its database. This PC's first read moves the window's old copy in
   * (Jagnar kept them only in the window before).
   */
  async loadMachine(): Promise<void> {
    const machine = shownMachine();
    const load = ++this.#loads;
    if (machine !== this.machine) {
      this.#read = false;
      this.#unsent = {};
    }
    try {
      let kept = await call<Values>(machine, "settings_get");
      if (load !== this.#loads) return;
      if (!machine && Object.keys(kept).length === 0) {
        const moved = machinePart(readLocal());
        if (Object.keys(moved).length) await call(null, "settings_set", { values: moved });
        if (load !== this.#loads) return;
        kept = moved;
      }
      const unsent = this.machine === machine ? this.#unsent : {};
      this.machine = machine;
      this.error = "";
      this.value = parseSettings(JSON.stringify({ ...kept, ...unsent, ...this.#windowPart() }));
      this.#read = true;
      this.#unsent = {};
      if (Object.keys(unsent).length) this.#send(machine, unsent);
      this.#keepLocal();
      this.#sync();
    } catch (e) {
      if (load !== this.#loads) return;
      this.error = e instanceof Error ? e.message : String(e);
      // Another machine's settings are never shown as this one's: its page shows the defaults and says why.
      if (machine !== this.machine) {
        this.machine = machine;
        this.value = parseSettings(JSON.stringify(this.#windowPart()));
        this.#sync();
      }
    }
  }

  #windowPart(): Values {
    const v = this.value as unknown as Values;
    return Object.fromEntries(WINDOW_KEYS.map((k) => [k, v[k]]));
  }

  /** The window's copy: its own keys always, This PC's settings when This PC is shown. */
  #keepLocal(): void {
    const base = this.machine ? readLocal() : machinePart(this.value as unknown as Values);
    localStorage.setItem(KEY, JSON.stringify({ ...base, ...this.#windowPart() }));
  }

  #send(machine: string | null, values: Values): void {
    const keys = Object.keys(values);
    for (const k of keys) this.#inflight.set(k, (this.#inflight.get(k) ?? 0) + 1);
    const done = () => {
      for (const k of keys) {
        const n = (this.#inflight.get(k) ?? 1) - 1;
        if (n > 0) this.#inflight.set(k, n);
        else this.#inflight.delete(k);
      }
    };
    this.#queue = this.#queue
      .then(() => call(machine, "settings_set", { values }))
      .then(done)
      .catch((e) => {
        done();
        if (this.machine === machine) this.error = e instanceof Error ? e.message : String(e);
      });
  }

  /**
   * F56: follows This PC's settings, so a change made elsewhere (another window of the same master, a command) shows
   * here and the next run start sends it (call once). Followed again after the master restarted.
   */
  async follow(): Promise<void> {
    await onThisPcLinkEnd(() => void this.#watch(true).catch(() => {}));
    await this.#watch(false).catch(() => {});
  }

  async #watch(again: boolean): Promise<void> {
    const events = new Channel<{ values?: Values }>();
    events.onmessage = (e) => {
      if (e?.values && typeof e.values === "object") this.heard(e.values);
    };
    await callThisPc("settings_watch", { onEvent: events });
    // After a restart the changes made meanwhile were not heard: read them again.
    if (again && this.#read && this.machine === null) await this.loadMachine();
  }

  /** A change another window or command made to This PC's settings: shown when This PC's settings are. */
  heard(values: Values): void {
    if (this.machine !== null || !this.#read) return;
    const news: Values = {};
    for (const [k, v] of Object.entries(machinePart(values))) {
      if (!this.#inflight.has(k) && !(k in this.#unsent)) news[k] = v;
    }
    if (!Object.keys(news).length) return;
    const merged: Values = { ...(this.value as unknown as Values) };
    for (const [k, v] of Object.entries(news)) {
      if (v === null) delete merged[k];
      else merged[k] = v;
    }
    this.value = parseSettings(JSON.stringify(merged));
    this.#keepLocal();
    this.#sync();
  }

  /** The agent list shows the chosen models of Jagnar's own agent. */
  #sync(): void {
    own.models = this.value.brain.models.map((m) => ({ id: m.id, label: m.label }));
  }

  #save(next: Settings): void {
    const before = this.value as unknown as Values;
    this.value = parseSettings(JSON.stringify(next));
    const changed = changedKeys(before, this.value as unknown as Values);
    this.#keepLocal();
    this.#sync();
    if (!Object.keys(changed).length) return;
    if (this.#read) this.#send(this.machine, changed);
    else this.#unsent = { ...this.#unsent, ...changed };
  }

  /** Waits until the changes made so far reached the machine (tests, and before the window closes). */
  flushed(): Promise<unknown> {
    return this.#queue;
  }

  set<K extends keyof Settings>(key: K, v: Settings[K]): void {
    this.#save({ ...this.value, [key]: v });
  }

  /** Sets or (with "") removes a project's rule for one kind of work. */
  setRule(projectId: string, type: string, model: string): void {
    const current = { ...(this.value.rules[projectId] ?? {}) };
    if (model) current[type] = model;
    else delete current[type];
    this.#save({ ...this.value, rules: { ...this.value.rules, [projectId]: current } });
  }

  agent(providerId: string): AgentSettings {
    return this.value.agents[providerId] ?? cleanAgent(providerId, null);
  }

  setAgent(providerId: string, patch: Partial<AgentSettings>): void {
    this.#save({
      ...this.value,
      agents: { ...this.value.agents, [providerId]: { ...this.agent(providerId), ...patch } },
    });
  }
}

export const settings = new SettingsStore();

/** Providers whose free tier Jagnar knows (the Rust side's `llm::free_tier`, same rule): Groq and NVIDIA NIM cover
 * every model; Google's Gemini API its Flash, Flash-Lite and Gemma text models. */
export function hasFreeTier(url: string): boolean {
  const host = (url.split("://")[1] ?? url).split(/[/:]/)[0].toLowerCase();
  return (
    ["api.groq.com", "integrate.api.nvidia.com", "generativelanguage.googleapis.com"].includes(host) ||
    isCloudflare(url)
  );
}

/** Cloudflare Workers AI's OpenAI-style address (`https://api.cloudflare.com/client/v4/accounts/<id>/ai/v1`). */
export function isCloudflare(url: string): boolean {
  const host = (url.split("://")[1] ?? url).split(/[/:]/)[0].toLowerCase();
  return host === "api.cloudflare.com" && /\/ai\/v1\/?$/.test(url.trim());
}

/** The account ID in a Cloudflare Workers AI address ("" when it is not filled in yet). */
export function cloudflareAccount(url: string): string {
  const id = /\/accounts\/([^/]+)\/ai\/v1/.exec(url)?.[1] ?? "";
  return id === "ACCOUNT_ID" ? "" : id;
}

/** The Workers AI address for an account ID. */
export function cloudflareUrl(account: string): string {
  return `https://api.cloudflare.com/client/v4/accounts/${account.trim() || "ACCOUNT_ID"}/ai/v1`;
}

export function freeTier(url: string, name: string): boolean {
  const host = (url.split("://")[1] ?? url).split(/[/:]/)[0].toLowerCase();
  const n = name.toLowerCase();
  if (host === "api.groq.com" || host === "integrate.api.nvidia.com") return true;
  // Workers AI: 10,000 neurons a day free; its large models need a paid plan (the Rust side's `llm::free_tier`).
  if (host === "api.cloudflare.com")
    return isCloudflare(url) && !["kimi", "glm-5", "deepseek-v4", "inkling"].some((w) => n.includes(w));
  if (host === "generativelanguage.googleapis.com")
    return (
      (n.includes("flash") || n.includes("gemma")) &&
      !["image", "pro", "tts", "live", "audio", "embedding", "veo", "imagen", "transcribe"].some((w) => n.includes(w))
    );
  return false;
}
