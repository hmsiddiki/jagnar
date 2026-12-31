/**
 * O4 V-A: This PC's voice as the window sees it. The voice itself runs in This PC's master (the jagnar-voice helper);
 * the window follows what it says (wake, listening, heard, speaking, idle, the setup's progress), sends it commands
 * (listen, speak, stop, mute) and keeps its settings (Settings, Voice). Every window follows the same voice.
 */
import { actionsForVoice } from "$lib/voiceActions";
import { meaningChoices, replyForPick, sureEnough } from "$lib/voiceMeaning";
import { Channel, invoke } from "@tauri-apps/api/core";
import { getCurrentWebviewWindow } from "@tauri-apps/api/webviewWindow";
import { callThisPc, onThisPcLinkEnd } from "$lib/remote";
import { plainGate } from "$lib/gate";
import { keepLiveNoticeSeen, liveEyes, liveNoticeSeen } from "./liveEyes";
import { KeepListening, type KeepSwitch, type StayBy } from "$lib/voiceKeepListening";
import { freeDecide } from "./brain.svelte";
import { moodLine, personalityLines, type Personality } from "$lib/voiceMood";
import { settings as appSettings } from "./settings.svelte";
import { paidAgent } from "$lib/agents/providers";
import { viewAskOf, type ViewAsk } from "$lib/assistant/float";
import {
  CHECK_CASES,
  gradeOf,
  scoreCheck,
  strengthRelease,
  type CheckReply,
  type Graded,
  type StrengthCheck,
} from "$lib/voiceStrength";
import {
  Fallbacks,
  TALKER_NAMES,
  TALKER_SHORT,
  TALK_TIMEOUT_MS,
  fellBackSay,
  talkChain,
  tryLine,
  withTimeout,
  type Role,
} from "$lib/voiceFallback";
import {
  FIND_ASK,
  FIND_KINDS,
  choiceLabels,
  findKey,
  findQuestion,
  findResultOf,
  foundLine,
  knownForVoice,
  unlookedOf,
  pickedItem,
  withFoundName,
  type FindKind,
  type FoundItem,
  type FoundName,
} from "$lib/voiceFind";
import { SUMMARY_SYSTEM, summaryChain, summaryOf, summaryPrompt, thinForVoice, type VoiceThin } from "$lib/voiceThin";
import {
  STUDY_MAX,
  STUDY_MOMENTS,
  STUDY_SLOW_MS,
  STUDY_SYSTEM,
  restudyPrompt,
  studiedDetail,
  studyChain,
  carriesProject,
  projectModelsOf,
  projectOrder,
  projectSay,
  PROJECT_NONE_SAY,
  STUDY_NONE_SAY,
  withoutProjectDetail,
  studyLogLine,
  studyOf,
  studyPrompt,
} from "$lib/voiceStudy";
import {
  ADD_DOS,
  ADD_RULES,
  ADD_YES_MS,
  aboutOf,
  addLogged,
  addReplyOf,
  addedForVoice,
  addedSay,
  movedTask,
  noteEntry,
  PLACE_ASK,
  placeLearned,
  placePicked,
  placeQuestion,
  placesForVoice,
  planJob,
  projectIdOf,
  reminderTask,
  repeatWords,
  runsByItself,
  scheduleOf,
  taskQuestion,
  voiceTask,
  whenWords,
  whereWords,
  withPlace,
  type AddReply,
  type Added,
  type PlaceLearned,
} from "$lib/voiceAdd";
import {
  SELF_DOS,
  SELF_ROUTES,
  SELF_RULES,
  SELF_YES_MS,
  changeQuestion,
  selfFacts,
  selfFactsLine,
  selfLogged,
  selfLookup,
  selfReplyOf,
  type SelfChange,
  type SelfReply,
} from "$lib/voiceSelf";
import type { NewTask, Task } from "./tasks.svelte";
import { followLine, type Follow } from "$lib/voiceFollow";
import {
  WORK_WHYS,
  handOffSay,
  paidLimited,
  projectSeat,
  screenHandOff,
  stuckTakeOver,
  sentLine,
  workerBrief,
  workerSeat,
  type WorkHave,
  type WorkerSeat,
} from "$lib/voiceHandOff";

export type VoiceSettings = {
  on: boolean;
  wake: boolean;
  /** How it shows that it listens: a silent desktop notice (with the tray), or a small always-on-top bubble. */
  sign: "notice" | "bubble";
  voice: number;
  speed: number;
  mic: string;
  speaker: string;
  /** What stops it while it talks: the wake word (safe with speakers) or any speech (headphones). */
  barge_in: "wake" | "any";
  listen_lang: string;
  speak_lang: string;
  quiet_ms: number;
  /** Seconds a job's yes-or-no question waits for each answer once said (the microphone stays open). */
  answer_wait?: number;
  end_silence: number;
  /** Read every finished chat reply aloud (switched by saying so, or here). */
  read_replies: boolean;
  /** Keep listening (a long conversation): no "Hey Jagnar" needed and quiet never ends it, until the user says stop. */
  stay?: boolean;
  /** Who switched keep listening on: "user" (by hand or by voice), "often" (called often) or "job" (a chat the voice
   * runs); the voice's own switch ends after ten quiet minutes, the user's never (owner 2026-12-22). */
  stay_by?: StayBy;
  /** Who thinks for the voice: "" (Claude Code kept warm when installed, else the free models), "claude", "local"
   * (a model in this computer's Ollama, `thinker_model`) or "free" (the free models in Settings, Models). */
  thinker?: "" | "claude" | "local" | "free" | "cloudflare" | "gemini";
  thinker_model?: string;
  /** PLAN-VOICE-HANDS 21: who checks the actions of a light talker picked by hand ("" = the cleverest strong one). */
  judge?: "" | Talker;
  /** PLAN-VOICE-HANDS 20: short checks of models the strength table does not know, by model id. */
  strength_checks?: Record<string, StrengthCheck>;
  /** PLAN-VOICE-HANDS 11: the Cloudflare Workers AI model "cloudflare" talks with ("" = CLOUDFLARE_TALK). */
  cf_model?: string;
  /** The Claude model "claude" talks with through Claude Code ("" = Claude Code's quick model, as before). Offered in
   * Settings, Voice; never switched by Jagnar itself. */
  claude_talk_model?: string;
  /** PLAN-VOICE-HANDS 39: the model that reviews a light paid talker's actions ("" = the agent's reviewer, Opus for
   * Claude Code; REVIEW_OFF = none, the light talker acts alone as the user chose). Never switched by Jagnar. */
  claude_review_model?: string;
  /** Where real jobs go: "auto" (the paid agent when there is one and its limit allows, else a free agent the user
   * set up), "paid", "free", or "same" (all on the voice's own model). */
  worker?: Worker;
  /** Hard questions are quietly asked of the paid model and the answer is spoken (on by default with a paid agent). */
  ask_paid?: boolean;
  /** V3: who reads the screen for jobs on it: "" (Claude Code, Sonnet, when installed), "claude:<model>",
   * "local:<Ollama model>" or "online:<provider/model>" (Settings, Models). The model must read pictures. */
  screen_reader?: string;
  /** S6, PLAN-SEARCH: the web search for fresh facts: Jagnar's own (empty), the user's service first ("brave" or
   * "tavily", with their key; "searxng", their own at `search_url`), or none ("off": the browser is offered). */
  search?: "" | "brave" | "tavily" | "searxng" | "off";
  search_url?: string;
  /** S5: simple things (stop, go on, open a part of the app, the time) decided on this computer, no model call. */
  decide_here?: boolean;
  /** What it calls the user when woken ("Yes, boss?"); also given to the thinking model (M1). */
  user_name: string;
  /** How it talks (docs/PLAN-MOOD.md M1): warm friend (default), calm colleague, or plain. */
  personality?: Personality;
  /** M2: hear the mood from the sound of the voice (on by default; only a mood word goes to the model). */
  hear_mood?: boolean;
  /** Only my voice: other voices (a TV, other people) are let go; works once the voice print has 3 wakes. */
  only_me?: boolean;
  /** How the listener writes the user's own "Hey Jagnar" (taught in Settings, Voice). */
  wake_words: string[];
  /** The user's own calling name besides "Jagnar" (one; empty = none), heard by its sounds. */
  wake_name?: string;
  /** "simple" (in the first download) or "extended" (a bigger listener, fetched when chosen). */
  listener: "simple" | "extended";
  /** Hearing online with the user's own key ("groq" or "deepgram"); empty: this computer's listener. */
  online?: "" | "groq" | "deepgram";
  /** Take room noise out of the microphone (older switch; `noise` wins when set). */
  denoise: boolean;
  /** Clean room noise: off, light (RNNoise) or strong (DPDFNet, fetched when chosen). */
  noise: "off" | "light" | "strong" | "";
  /** How long a pause ends what the user says (ms). */
  pause_ms: number;
  /** The voice's log on this machine (part of the user's memory; on by default). */
  log?: boolean;
  /** How many days the log keeps (30 by default). */
  log_days?: number;
  /** Learn the words the listener mishears for the user (owner 2026-12-04: an option, never a rule; on by default
   * since PLAN-VOICE-HANDS 17 until the user turns it off, which sets `learn_misheard_set`). */
  learn_misheard?: boolean;
  learn_misheard_set?: boolean;
  /** The misheard words learned so far (the user sees and deletes them in Settings, Voice). */
  misheard?: Misheard[];
  /** PLAN-VOICE-HANDS 16: short notes the judge wrote when it fixed a turn, newest first (hints, never rules; the user
   * sees and deletes them in Settings, Voice). */
  notes?: JudgeNote[];
  /** PLAN-VOICE-HANDS 23: the user's answers to "which one did you mean", heard form -> meant item, newest first (the
   * user sees and deletes them in Settings, Voice). */
  found_names?: FoundName[];
  /** PLAN-VOICE-HANDS 30: the user's answers to "with the project, or on its own": kind of thing -> where, newest
   * first (the user sees and deletes them in Settings, Voice). */
  places?: PlaceLearned[];
  /** PLAN-VOICE-HANDS 25: the models that may get project details (missing = PROJECT_MODELS_DEFAULT). */
  project_models?: Talker[];
  /** Names and words the user says that a listener may not know ("Dhaka Post"): hints for online hearing. */
  hear_names?: string[];
  /** Per microphone + speaker pair ("mic | speaker"): the voice check's settings, numbers and when (V5). */
  profiles?: Record<string, { values?: Record<string, unknown>; numbers?: Record<string, unknown>; checked?: string }>;
};

/** A word the listener wrote wrongly for the user, and what they meant. */
export type Misheard = { heard: string; meant: string };

/** One turn kept in the voice's log (voice_log.rs). */
export type LoggedTurn = { t: number; heard: string; listener: string; route: string; said: string };

/** What a reply did, in a few words for the log. */
export function loggedSaid(r: VoiceReply): string {
  switch (r.do) {
    case "answer":
    case "end":
    case "fail":
      return r.say;
    case "screen":
      return `screen job: ${r.goal}${r.skill ? ` (skill: ${r.skill})` : ""}`;
    case "lesson":
      return "lesson started";
    case "note":
      return "lesson note";
    case "lesson_end":
      return `lesson ended${r.name ? `: ${r.name}` : ""}`;
    case "lesson_cancel":
      return "lesson dropped";
    case "pc":
      return `${r.act} ${r.target}`;
    case "app":
      return `app: ${r.action}`;
    case "chat":
      return `to the chat: ${r.message}`;
    case "look":
      return `look: ${r.goal}`;
    case "work":
      return `job for the worker (${r.why}): ${r.job}`;
    case "ask":
      return `hard question: ${r.question}`;
    case "search":
      return `web search: ${r.query}`;
    case "picture":
      return `picture: ${r.prompt}`;
    case "research":
      return `research: ${r.question}`;
    case "research_stop":
      return "stop the research";
    case "recall":
      return `looked back: ${r.query}`;
    case "find":
      return `find ${r.kind ? `${r.kind} ` : ""}${r.name}`;
    case "confirm":
      return r.yes ? "yes" : "no";
    case "read":
      return `read reply ${r.back}`;
    case "draft":
      return `in the chat box (not sent): ${r.text}`;
    case "draft_read":
      return "read the chat box";
    case "draft_send":
      return "sent the chat box";
    case "voice_off":
      return "no longer the chat's voice";
    default:
      if ((SELF_DOS as readonly string[]).includes(r.do)) return selfLogged(r as SelfReply);
      return (ADD_DOS as readonly string[]).includes(r.do) ? addLogged(r as AddReply) : "";
  }
}

/** Earlier talks found in the log, as lines for the model (local times). */
export function recallLines(turns: LoggedTurn[]): string {
  return turns
    .map((t) => {
      const when = new Date(t.t * 1000).toLocaleString();
      return t.heard
        ? `${when}: the user said "${t.heard}"; you: ${t.route}, ${t.said}`
        : `${when}: ${t.route}: ${t.said}`;
    })
    .join("\n");
}

/**
 * What the learning asks: facts about the user and how they work, for About me. Misheard words are looked for only
 * when the user turned that on (Settings, Voice; owner 2026-12-04: an option, never a rule); off, nothing about how
 * the user speaks is learned.
 */
export function learnSystem(misheard: boolean): string {
  return `You read a log of a user's talks with Jagnar, their voice assistant, and note lasting things about the user that help Jagnar work for them: how they work, their habits, which apps, browsers and sites they use, names they use for things, and their preferences. Only what the log clearly shows, and only things that stay true; never one-off requests, passwords, keys, account numbers or other secrets, never anything about other people. Skip anything already in "Already known". ${
    misheard
      ? `Also note words the speech listener wrote wrongly for this user and what they meant, only where the log makes the meaning clear (the user said it again rightly, corrected it, or Jagnar's answer shows it), never guesses; skip the ones in "Misheard already". Reply with one JSON object only: {"learned":[{"title":"short title","body":"one or two plain sentences"}],"misheard":[{"heard":"what the listener wrote","meant":"what the user meant"}]}, at most 5 learned items and 10 misheard pairs, or empty lists when there is nothing new.`
      : `Note nothing about how the user speaks or how the listener heard them (no misheard words). Reply with one JSON object only: {"learned":[{"title":"short title","body":"one or two plain sentences"}]}, at most 5 items, or {"learned":[]} when there is nothing new.`
  }`;
}
/** The learning with misheard words off (the default). */
export const LEARN_SYSTEM = learnSystem(false);

/**
 * The words the listener mishears for the user, for the voice's prompt: only while "Learn the words I'm misheard on"
 * is on. A hint read by meaning, never a word swap: the words may be meant as they were heard.
 */
/** A note the judge wrote: the words, and when (ms since 1970). */
export type JudgeNote = { text: string; at: number };

/** How many judge notes are kept, and how long one may be. */
export const NOTES_KEPT = 12;
export const NOTE_MAX = 160;

/**
 * The notes with a new one first (PLAN-VOICE-HANDS 16): cleaned and cut short; a note about the same thing (most of its
 * words in common with one kept) takes that one's place instead of adding one; at most NOTES_KEPT, newest first.
 */
export function withNote(notes: JudgeNote[] | undefined, text: string, at: number): JudgeNote[] {
  let t = text.replace(/\s+/g, " ").trim();
  if (t.length > NOTE_MAX) t = `${t.slice(0, NOTE_MAX - 1).trimEnd()}…`;
  const kept = notes ?? [];
  if (!t) return kept;
  return [{ text: t, at }, ...kept.filter((n) => !sameNote(n.text, t))].slice(0, NOTES_KEPT);
}

/** Two notes about the same thing: at least 60% of the shorter one's words are in the other. */
function sameNote(a: string, b: string): boolean {
  const words = (t: string) => new Set(t.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? []);
  const x = words(a);
  const y = words(b);
  const small = Math.min(x.size, y.size);
  if (small === 0) return false;
  let common = 0;
  for (const w of x) if (y.has(w)) common++;
  return common / small >= 0.6;
}

/**
 * PLAN-SELF 1 (owner 2026-12-27): the core's "About this Jagnar" text (this machine, the linked machines with their
 * state, how to reach them, features, settings) as a block of the talker's prompt; "" when there is none.
 */
export function selfBriefForVoice(text: string | null | undefined): string {
  const t = (text ?? "").trim();
  return t ? `\nAbout Jagnar (the app you are part of):\n${t}` : "";
}

/** The judge's notes for the talker and the judge, every turn: newest first, short, hints only. */
export function notesForVoice(notes: JudgeNote[] | undefined): string {
  const list = (notes ?? []).slice(0, NOTES_KEPT);
  return list.length
    ? `\nNotes from earlier fixes (newest first; hints to go by, not rules):\n${list.map((n) => `- ${n.text}`).join("\n")}`
    : "";
}

/** The note a judge's reply carries ("note"), or "". */
export function noteOf(raw: string): string {
  const v = replyObject(raw);
  return v && typeof v.note === "string" ? v.note.trim() : "";
}

export function misheardForVoice(s: Pick<VoiceSettings, "learn_misheard" | "misheard"> | undefined): string {
  const summary = s?.learn_misheard ? misheardSummary(s.misheard) : "";
  if (!summary) return "";
  return `\nWords the listener often writes wrongly for this user (meant: as it was written; read the user's words with these in mind, but they may mean the written words):\n${summary}`;
}

/** How many meanings and written forms per meaning the misheard summary keeps. */
export const MISHEARD_LINES = 12;
export const MISHEARD_FORMS = 3;

/**
 * PLAN-VOICE-HANDS 17: the misheard pairs folded into a short summary instead of a growing list: one line per meaning
 * with the ways it was written, newest first (the list keeps the newest last), at most MISHEARD_LINES lines of
 * MISHEARD_FORMS forms each.
 */
export function misheardSummary(list: Misheard[] | undefined): string {
  const by = new Map<string, { meant: string; forms: string[] }>();
  for (const m of [...(list ?? [])].reverse()) {
    const key = m.meant.trim().toLowerCase();
    if (!key || !m.heard.trim()) continue;
    const g = by.get(key) ?? { meant: m.meant.trim(), forms: [] };
    const form = m.heard.trim();
    if (g.forms.length < MISHEARD_FORMS && !g.forms.some((f) => f.toLowerCase() === form.toLowerCase()))
      g.forms.push(form);
    by.set(key, g);
  }
  return [...by.values()]
    .slice(0, MISHEARD_LINES)
    .map((g) => `"${g.meant}": ${g.forms.map((f) => `"${f}"`).join(", ")}`)
    .join("\n");
}

export type VoiceStatus = {
  /** Why voice cannot be on this computer, or null. */
  available: string | null;
  helper: boolean;
  models: boolean;
  settingUp: boolean;
  running: boolean;
  state: string;
  muted: boolean;
  devices: { inputs?: string[]; outputs?: string[]; voices?: number } | null;
  error: string;
  settings: VoiceSettings;
  downloadMb: number;
  extendedReady: boolean;
  extendedMb: number;
  /** What the extended listener still fetches for the chosen language (MB). */
  extendedToFetchMb?: number;
  strongNoiseReady?: boolean;
  strongNoiseMb?: number;
  /** M2: the mood model is fetched; its size. */
  moodReady?: boolean;
  moodMb?: number;
};

export type VoiceEvent = { ev: string; [k: string]: unknown };

/** PLAN-SEARCH 6: how a research stands (web_research.rs). */
export interface ResearchState {
  id: string;
  state: "working" | "done" | "stopped" | "failed";
  note: string;
  path?: string;
  short?: string;
  error?: string;
}

/** V3: a job on the screen (screen_loop.rs status). */
export type ScreenJob = {
  id: string;
  goal: string;
  by: string;
  state: "working" | "asking" | "done" | "stopped" | "failed";
  steps: number;
  asking: string;
  secs: number;
  say?: string;
  /** Stage K: the skill the job follows. */
  skill?: { id: string; name: string } | null;
  /** Voice hands step 6: the job waits for a one-time code; the next words go to it, never to a model. */
  code?: boolean;
  /** PLAN-VOICE-HANDS 8: why it ended stuck ("failed_twice", "no_progress", "long"), so the worker takes it over. */
  stuck?: string;
  /** What it did (sent with a stuck job). */
  story?: string[];
};

/** K4: a lesson ("watch me") going on, as skill_watch.rs tells it. */
export type Lesson = { id: string; secs: number; lines: number };

export type OpenWindow = { title: string; app: string; minimized?: boolean };

/** Programs a user names to do something in ("in Vivaldi"): the request needs the screen, not a blind open. */
const NAMED_APPS =
  /\b(?:in|on|with|using|inside)\s+(?:my\s+|the\s+)?(vivaldi|chrome|google chrome|edge|microsoft edge|firefox|brave|opera|safari|arc|orion|excel|word|outlook|gmail|thunderbird|explorer|file explorer|finder|notepad|vs ?code|visual studio code|terminal|powershell|whatsapp|telegram|slack|teams|discord|spotify)\b/i;

/** Words that place a request outside Jagnar's window: a browser, a website, a tab. */
const OTHER_PLACE = /\b(?:web\s*)?(?:browser|browsers|website|web site|webpage|web page|tab)\b/i;

/** The main name of a web address ("https://pagespeed.web.dev/" -> "pagespeed"; "www.youtube.com" -> "youtube"). */
export function siteName(url: string): string {
  const host = url
    .replace(/^[a-z]+:\/\//i, "")
    .split(/[/?#:]/)[0]
    .toLowerCase()
    .replace(/^www\./, "");
  return host.split(".")[0] ?? "";
}

/**
 * The routing guard: a quick open ("pc" open_url/open_app) or an empty app action becomes a screen job when the user
 * named the app to do it in, or when the site or app is already open in a window (the screen job switches to it).
 */
export function toScreenWhenNeeded(r: VoiceReply, raw: string, text: string, windows: OpenWindow[]): VoiceReply {
  const goal = `${text.trim()} (first check whether it is already open in a window or browser tab and switch to it instead of opening it again)`;
  const say = "say" in r && r.say ? r.say : "On it. Hands off the mouse for a moment.";
  if (r.do !== "app" && /"do"\s*:\s*"app"/.test(raw)) return { do: "screen", goal, say };
  // An app action for words that name a browser, a website or another program never opens a part of Jagnar
  // (Windows 2026-12-21: "open Dhaka Post in browser", misheard, opened the backup settings).
  if (r.do === "app" && !r.action.startsWith("listening:") && (NAMED_APPS.test(text) || OTHER_PLACE.test(text)))
    return { do: "screen", goal, say };
  if (r.do !== "pc" || (r.act !== "open_url" && r.act !== "open_app")) return r;
  if (NAMED_APPS.test(text)) return { do: "screen", goal, say };
  const key = (r.act === "open_url" ? siteName(r.target) : r.target).toLowerCase().replace(/[^a-z0-9]/g, "");
  const open = windows.some((w) => {
    const t = w.title.toLowerCase().replace(/[^a-z0-9]/g, "");
    return (
      key.length >= 3 &&
      (t.includes(key) ||
        (r.act === "open_app" &&
          w.app
            .toLowerCase()
            .replace(/\.exe$/, "")
            .replace(/[^a-z0-9]/g, "") === key))
    );
  });
  return open ? { do: "screen", goal, say } : r;
}

/** The open windows as lines for the voice model: at most 20, Jagnar's own left in, titles cut at 120 characters. */
export function windowLines(windows: OpenWindow[]): string {
  return windows
    .filter((w) => w.title.trim())
    .slice(0, 20)
    .map((w) => {
      const t = w.title.trim();
      return `- ${t.length > 120 ? `${t.slice(0, 120)}…` : t} (${w.app.replace(/\.exe$/i, "")}${w.minimized ? ", minimized" : ""})`;
    })
    .join("\n");
}

/** PLAN-ASSISTANT 1: the local text model that reads the screen's list in the automatic chain (a Qwen in Ollama);
 * never a code model (owner 2026-12-21: qwen2.5-coder was picked and took 1.5 minutes for one step). */
export function textReader(localModels: string[] = []): string {
  return localModels.find((m) => /qwen/i.test(m) && !/coder/i.test(m)) ?? "";
}

/**
 * V3: the `voice_do` arguments for who reads the screen (the setting `screen_reader`). "" is the automatic chain
 * (PLAN-ASSISTANT 1): the list as text to a local Qwen, a picture to Gemini Flash-Lite, then Claude Code. NVIDIA never
 * reads the screen: a choice of it gets the chain.
 */
export function screenReaderArgs(choice: string, localModels: string[] = []): Record<string, unknown> {
  if (choice.startsWith("claude:")) return { via: "claude", model: choice.slice(7) };
  if (choice.startsWith("local:")) return { via: "local", model: choice.slice(6) };
  if (choice.startsWith("online:") && !choice.startsWith("online:nvidia/")) {
    const id = choice.slice(7);
    const cut = id.indexOf("/");
    const provider = appSettings.value.brain.providers.find((p) => p.id === id.slice(0, cut));
    if (cut < 0 || !provider) return { via: "online", model: "" };
    return {
      via: "online",
      model: id.slice(cut + 1),
      endpoint: { id: provider.id, kind: provider.kind, url: provider.url },
    };
  }
  const text = textReader(localModels);
  return text ? { via: "auto", text } : { via: "auto" };
}

/** The keys the voice uses, kept with the model keys: online listeners (groq, deepgram) and web search (brave, tavily). */
export type VoiceKey = "groq" | "deepgram" | "brave" | "tavily";

export type VoiceThinkers = {
  claude: boolean;
  models: { name: string; gb: number }[];
  cardGb: number;
  ramGb: number;
  /** Memory free right now (0 when unknown): Nemotron 4B on this computer is offered with 5 GB or more. */
  freeRamGb?: number;
  /** This PC keeps a Google AI Studio key (Gemini free talks with it). */
  geminiKey?: boolean;
  searchKey?: boolean;
  /** PLAN-VOICE-HANDS 11: This PC's Workers AI address (with the account ID) when it keeps a Cloudflare token. */
  cloudflareUrl?: string;
  suggest: { kind: "local" | "claude" | "free"; model: string; why: string };
};

/** Where the voice's real jobs go (Settings, Voice, "Work goes to"). */
export type Worker = "auto" | "paid" | "free" | "same";
/** Who talks, once Automatic is decided. */
export type Talker = "cloudflare" | "gemini" | "local" | "free" | "claude";

/** The Cloudflare Workers AI model the voice talks with when no other was picked. Measured 2026-12-21 with the voice
 * rules (about 2,400 tokens in), 5 tries each: gpt-oss-20b right 5/5 in 1.1-1.9 s, about 48 neurons a turn (about 200
 * turns a day free); Llama 3.3 70B 5/5 1.5-2.0 s 71; Llama 4 Scout 5/5 2.0-3.4 s 61; Mistral Small 3/5. */
export const CLOUDFLARE_TALK = "@cf/openai/gpt-oss-20b";

/** The Gemini model the voice talks with (Google AI Studio free tier, the user's own key): the fast small one, as the
 * screen reader uses. */
export const GEMINI_TALK = "models/gemini-3.5-flash-lite";

/** Nemotron 4B on this computer (Ollama). */
export const NEMOTRON_LOCAL = "nemotron-mini:4b";
/** Free memory needed before Nemotron 4B on this computer is offered. */
export const NEMOTRON_LOCAL_GB = 5;

/** The talkers that can be picked by hand in "Voice talks with". */
const PICKABLE: string[] = ["claude", "local", "free", "cloudflare", "gemini"];

/** The talker picked by hand, or "" for Automatic: a pick Jagnar no longer has (Nemotron free, removed 2026-12-30)
 * reads as Automatic. */
export function pickedTalker(s: Pick<VoiceSettings, "thinker"> | undefined): VoiceSettings["thinker"] {
  const t = s?.thinker ?? "";
  return PICKABLE.includes(t) ? t : "";
}

/**
 * Who talks for the voice (owner 2026-12-18, option A; PLAN-VOICE-HANDS 13, owner 2026-12-22): a model picked by hand
 * does it all, talking and deciding; Automatic is Cloudflare Workers AI when its token is kept, else the judge
 * (judgeOf) talks and decides alone (Gemini free when its key is kept), so the voice always has someone to talk.
 * Nemotron free was removed (owner 2026-12-30): 3-21 s a turn on NVIDIA's free service, its replies missed the
 * format so every turn went to the judge too, and its Bangla came out broken.
 */
export function talkerOf(s: Pick<VoiceSettings, "thinker" | "thinker_model"> | undefined, have: TalkHave): Talker {
  const t = pickedTalker(s);
  // Not read yet (undefined): the warm session is tried, and the free models answer when it cannot.
  const claude = have.claude ?? true;
  if (t === "local") return s?.thinker_model ? "local" : claude ? "claude" : "free";
  if (t) return t;
  if (have.cloudflareUrl) return "cloudflare";
  return judgeOf(s, have);
}

/** What talkerOf and judgeOf know of This PC. */
export type TalkHave = {
  geminiKey?: boolean;
  claude?: boolean;
  cloudflareUrl?: string;
  /** Free models are set up in Settings, Models. */
  free?: boolean;
};

/** The judges a light talker picked by hand may get, cleverest first (PLAN-VOICE-HANDS 21). */
export const JUDGE_PICKS: Talker[] = ["gemini", "claude", "cloudflare", "free"];

/** Whether a talker may judge a free one: strong, and the paid agent always (as before section K: it judges with its
 * own models, whatever its quick talker is graded). */
export function judgeStrong(t: Talker, strong: (t: Talker) => boolean): boolean {
  return t === "claude" || strong(t);
}

/** Whether a talker can answer here, as far as talkerOf and judgeOf know. */
export function talkerSetUp(t: Talker, have: TalkHave): boolean {
  if (t === "gemini") return !!have.geminiKey;
  if (t === "claude") return have.claude === true;
  if (t === "cloudflare") return !!have.cloudflareUrl;
  if (t === "free") return !!have.free;
  return false;
}

/**
 * Who decides (the judge, PLAN-VOICE-HANDS 13 and 21, owner 2026-12-22). Automatic: the cleverest there is: Gemini
 * free, else the paid agent (the last choice, it spends the user's limits), else Cloudflare, else the free models. A model picked by hand in "Voice talks with" decides by itself when it is strong
 * (how clever it is counts, not its price); a light or not yet graded one gets a judge: the one picked in "Decides
 * with", else the cleverest strong one set up here, else (nobody) itself.
 */
export function judgeOf(
  s: Pick<VoiceSettings, "thinker" | "thinker_model" | "judge"> | undefined,
  have: TalkHave,
  strong: (t: Talker) => boolean = () => true,
): Talker {
  if (pickedTalker(s)) {
    const talker = talkerOf(s, have);
    // The paid agent is never judged by a free model (PLAN-VOICE-HANDS K): its own reviewer checks a light paid
    // talker, and that review stays on the paid side.
    if (talker === "claude" || strong(talker)) return talker;
    const picked = s?.judge;
    if (picked && picked !== talker && talkerSetUp(picked, have)) return picked;
    return JUDGE_PICKS.find((t) => t !== talker && talkerSetUp(t, have) && judgeStrong(t, strong)) ?? talker;
  }
  const claude = have.claude ?? true;
  if (have.geminiKey) return "gemini";
  if (have.claude === true) return "claude";
  if (have.cloudflareUrl) return "cloudflare";
  return claude ? "claude" : "free";
}

/**
 * The model id a talker is graded by (PLAN-VOICE-HANDS 19): its own model, or the first of the free models. The paid
 * agent is graded by the model it talks with (PLAN-VOICE-HANDS 38): the one picked in Settings, Voice, else the
 * agent's talker role (`paidTalker`, Haiku for Claude Code), else Claude Code's quick model.
 */
export function strengthIdOf(
  t: Talker,
  s: Pick<VoiceSettings, "thinker_model" | "cf_model" | "claude_talk_model"> | undefined,
  firstFree: string,
  paidTalker = "",
): string {
  if (t === "claude") return s?.claude_talk_model?.trim() || paidTalker || "haiku";
  if (t === "gemini") return GEMINI_TALK;
  if (t === "cloudflare") return s?.cf_model?.trim() || CLOUDFLARE_TALK;
  if (t === "local") return s?.thinker_model?.trim() || NEMOTRON_LOCAL;
  return firstFree;
}

/** "Reviewed by: Off" (Settings, Voice, Paid). */
export const REVIEW_OFF = "off";

/**
 * PLAN-VOICE-HANDS 39: the model that reviews the paid talker's actions, or "" when it acts alone: a strong talker
 * (Sonnet, Opus, Fable, picked by hand) and a reviewer switched off act alone; else the reviewer picked in Settings,
 * Voice, else the agent's reviewer role. A reviewer that is the talker itself is no review.
 */
export function paidReviewerOf(
  s: Pick<VoiceSettings, "claude_review_model"> | undefined,
  talkerModel: string,
  roleReviewer: string,
  talkerStrong: boolean,
): string {
  const pick = s?.claude_review_model?.trim() ?? "";
  if (pick === REVIEW_OFF || talkerStrong) return "";
  const reviewer = pick || roleReviewer;
  return reviewer && reviewer !== talkerModel ? reviewer : "";
}

/** What the review did with the talker's action, for the voice log: the same action approved, another one in its
 * place corrected, or no action at all (an answer, a question) stopped. */
export function reviewDecision(talkerRaw: string, reviewRaw: string): "approved" | "corrected" | "stopped" {
  const a = parseReply(talkerRaw);
  const b = parseReply(reviewRaw);
  if (["answer", "ask", "ignore", "fail"].includes(b.do)) return "stopped";
  const key = (r: VoiceReply) => {
    const x = r as unknown as Record<string, unknown>;
    return JSON.stringify(["do", "act", "target", "action", "message", "goal"].map((k) => String(x[k] ?? "")));
  };
  return key(a) === key(b) ? "approved" : "corrected";
}

/** A turn's words for the short strength check: the voice's own turn, with nothing else open. */
export function checkPrompt(says: string, now: Date): string {
  return `The user is working in: no project.\nThe user's language: English.\n${clockLine(now)}\n\nWhat you can open in the app (id: what it opens):\n${actionsForVoice()}\n\nThe user says now: ${says}`;
}

/** Nemotron 4B on this computer is offered when it is there already or 5 GB+ memory is free. */
export function localNemotronOffered(freeRamGb: number, models: { name: string }[]): boolean {
  return models.some((m) => m.name.startsWith("nemotron-mini")) || freeRamGb >= NEMOTRON_LOCAL_GB;
}

/** The setup for one call to Cloudflare Workers AI: This PC's address (it carries the account ID) and the model. */
export function cloudflareSetup(url: string, model: string) {
  const name = model.trim() || CLOUDFLARE_TALK;
  return {
    endpoints: [{ id: "cloudflare", kind: "openai", url }],
    // Brief thinking with room for the answer: Cloudflare's default cap (256 tokens) was used up by gpt-oss's thinking
    // on a voice turn, leaving an empty answer (measured 2026-12-21: low effort answered right in 0.9-1.1 s).
    models: [{ id: `cloudflare/${name}`, local: false, free: true, thinkLow: true, idleSecs: TALK_TIMEOUT_MS / 1000 }],
  };
}

/** The longest a whole streamed answer (Cloudflare, Gemini) may take: it is given up sooner after TALK_TIMEOUT_MS
 * without a word. */
export const STREAM_WHOLE_MS = 120_000;

/** The computer's date and time for the talker (owner 2026-12-21: asked "what time is it?", Nemotron answered that it
 *  has no clock when the small picker on this computer missed the question). */
export function clockLine(now: Date): string {
  const when = now.toLocaleString("en-GB", {
    weekday: "long",
    day: "numeric",
    month: "long",
    year: "numeric",
    hour: "numeric",
    minute: "2-digit",
    hour12: true,
  });
  const zone = Intl.DateTimeFormat().resolvedOptions().timeZone;
  return `Now on this computer: ${when}${zone ? ` (${zone})` : ""}. Answer questions about the time, the day or the date from this; never say you have no clock.`;
}

/** The setup for one call to Gemini free: Google AI Studio's OpenAI-compatible address and the small fast model. */
export function geminiSetup() {
  return {
    endpoints: [{ id: "gemini", kind: "openai", url: "https://generativelanguage.googleapis.com/v1beta/openai" }],
    models: [{ id: `gemini/${GEMINI_TALK}`, local: false, free: true, idleSecs: TALK_TIMEOUT_MS / 1000 }],
  };
}

/** The voice's saved choices with their defaults: work goes "auto"; hard questions go to the paid model when one exists. */
export function workSettings(
  s: Pick<VoiceSettings, "worker" | "ask_paid"> | undefined,
  claude: boolean,
): { worker: Worker; askPaid: boolean } {
  const w = s?.worker;
  return {
    worker: w === "paid" || w === "free" || w === "same" ? w : "auto",
    askPaid: claude && s?.ask_paid !== false,
  };
}

/** The default voices' names (Supertonic 3: five female, five male). */
export const VOICE_NAMES = ["F1", "F2", "F3", "F4", "F5", "M1", "M2", "M3", "M4", "M5"];

/** Languages the default voice speaks (Supertonic 3) and the listening model understands (Whisper). */
export const SPEAK_LANGS: [string, string][] = [
  ["en", "English"],
  ["hi", "Hindi"],
  ["ar", "Arabic"],
  ["de", "German"],
  ["es", "Spanish"],
  ["fr", "French"],
  ["id", "Indonesian"],
  ["it", "Italian"],
  ["ja", "Japanese"],
  ["ko", "Korean"],
  ["nl", "Dutch"],
  ["pl", "Polish"],
  ["pt", "Portuguese"],
  ["ru", "Russian"],
  ["tr", "Turkish"],
  ["uk", "Ukrainian"],
  ["vi", "Vietnamese"],
];

export const LISTEN_LANGS: [string, string][] = [
  ["", "Any language (found by itself)"],
  ["bn", "Bangla"],
  ...SPEAK_LANGS,
];

/** One line of the conversation shown in the assistant tab: what the user said, or what Jagnar said. */
export type TalkLine = { who: "you" | "jagnar"; text: string; at: number };
/** How many lines the assistant tab keeps (older ones drop off the top). */
export const TALK_LINES_KEPT = 200;

/**
 * The lines with one more: empty text and a repeat of the last line are left out; only the newest are kept.
 */
export function withLine(lines: TalkLine[], who: TalkLine["who"], text: string, at = Date.now()): TalkLine[] {
  const t = text.trim();
  const last = lines[lines.length - 1];
  if (!t || (last && last.who === who && last.text === t)) return lines;
  return [...lines, { who, text: t, at }].slice(-TALK_LINES_KEPT);
}

class Voice {
  status = $state<VoiceStatus | null>(null);
  /** The conversation in this window so far (the assistant tab shows it); kept only while the app runs. */
  lines = $state<TalkLine[]>([]);

  /**
   * What the assistant shows it is doing (the sidebar orb and the assistant tab): off, muted, the voice's own state,
   * or working while it does a job without the screen ("look into it").
   */
  get assistantMode(): string {
    if (!this.on) return "off";
    if (this.state === "muted") return "muted";
    // The chat's microphone dictating is not the voice: the face does not listen or think for it.
    const state = this.dictation && (this.state === "listening" || this.state === "waiting") ? "idle" : this.state;
    if ((this.working || this.chatsWorking > 0) && state !== "speaking" && state !== "listening") return "working";
    return state;
  }
  /** idle, listening, waiting (thinking), speaking, muted, setup, starting, off */
  state = $state("off");
  level = $state(0);
  /** How loud its own speech is now (the assistant orb moves with it). */
  outLevel = $state(0);
  /** PLAN-ASSISTANT 6c/7: something asked to show, hide, float or bring back the assistant ("show yourself", "hide",
   * "float", "come back"): the voice action assistant:* or the helper's "assistant_view" event. */
  viewAsk = $state<{ view: ViewAsk; at: number } | null>(null);
  /** What it is saying now. */
  said = $state("");
  /** Working without the screen ("look into it"): what it is doing now, shown on the voice bar while it glows. */
  working = $state("");
  progress = $state<{ done: number; total: number; file: string } | null>(null);
  error = $state("");
  heard = $state("");
  /** M2: the mood the voice heard in the last talk ("" when none or unsure). */
  heardMood = "";
  /** Whether the last talk was in the user's own voice (voice print), or null when the voice could not tell. */
  heardMe: boolean | null = null;
  /** A microphone + speaker pair never checked is in use: the voice check is offered (docs/PLAN-VOICE-CHECK.md). */
  checkOffer = $state<{ mic: string; speaker: string } | null>(null);
  /** The live watch: something it fixed by itself, or something to ask about (the microphone set too loud). */
  watchNote = $state<{ issue: string; say: string; changeDb?: number } | null>(null);
  /** PLAN-LIVE-MODE step 14: the one-time notice that Google sees the screen during screen jobs is up. */
  liveNotice = $state(false);
  private following = false;
  private handlers = new Set<(e: VoiceEvent) => void>();
  /** This window leads the event being handled: only the lead speaks, logs and hands a stuck job on; the other
   * windows following the voice only show it (Windows voice log 2026-12-26: each open window handed the same stuck
   * screen job to Claude Code, and both spoke). The core marks one follower as lead on each event. */
  #lead = true;

  /** Starts following This PC's voice (once per window). */
  async follow(): Promise<void> {
    if (this.following) return;
    this.following = true;
    const channel = new Channel<VoiceEvent>();
    channel.onmessage = (e) => this.handle(e);
    try {
      const st = await callThisPc<VoiceStatus>("voice_follow", { onEvent: channel, main: isMainWindow() });
      this.status = st;
      this.state = st.state;
      void onThisPcLinkEnd(() => {
        // The master started again: follow the new one.
        this.following = false;
        setTimeout(() => void this.follow(), 3000);
      });
    } catch (e) {
      this.following = false;
      this.error = plainGate(String(e));
    }
  }

  /** Something that wants every event (the chat's talk, the bubble). Gives back the function that stops it. */
  onEvent(fn: (e: VoiceEvent) => void): () => void {
    this.handlers.add(fn);
    return () => this.handlers.delete(fn);
  }

  private handle(e: VoiceEvent) {
    // An event without the mark (an older core) is led by every window, as before.
    this.#lead = e.lead !== false;
    const lead = this.#lead;
    switch (e.ev) {
      case "setup":
        this.state = "setup";
        this.progress = { done: Number(e.done ?? 0), total: Number(e.total ?? 0), file: String(e.file ?? "") };
        break;
      case "setup_done":
        this.progress = null;
        break;
      case "ready":
        this.state = "idle";
        this.error = "";
        void this.refresh();
        break;
      case "settings":
        // PLAN-SELF 3: a chat changed a voice setting (after the user's Allow): read them again to show it.
        void this.refresh();
        break;
      case "listening":
        this.state = "listening";
        this.heard = "";
        this.listenWhy = String(e.why ?? "");
        break;
      case "level":
        this.level = Number(e.v ?? 0);
        break;
      case "devices":
        if (this.status?.devices) {
          this.status.devices.inputs = e.inputs as string[];
          this.status.devices.outputs = e.outputs as string[];
        }
        break;
      case "partial":
        if (!this.dictation) this.heard = String(e.text ?? "");
        break;
      case "look":
        // A step of "look into it", while the look is still on.
        if (this.working) this.working = String(e.text ?? "");
        break;
      case "heard":
        this.state = "waiting";
        // Words dictated into a chat box are the chat's, not a talk with the voice.
        if (this.dictation) {
          this.level = 0;
          if (typeof e.turn === "number") this.turn = e.turn;
          break;
        }
        // Voice hands step 6: a one-time code said for a job is not shown or kept.
        this.heard = this.wantsCode() ? "(code)" : String(e.text ?? "");
        this.lines = withLine(this.lines, "you", this.heard);
        // M2: how the voice sounded in this talk (a word, or nothing when the helper was not sure).
        this.heardMood = typeof e.mood === "string" ? e.mood : "";
        // Voice hands step 5: a level-2 yes counts only in the user's own voice.
        this.heardMe = typeof e.me === "boolean" ? e.me : null;
        this.level = 0;
        if (typeof e.turn === "number") this.turn = e.turn;
        break;
      case "meaning":
        this.#meaningWaits.get(String(e.id ?? ""))?.(e);
        break;
      case "more_talk":
        // The user went on talking before the answer: the answer being made is dropped (owner 2026-12-02).
        if (typeof e.turn === "number") this.turn = e.turn;
        break;
      case "stale":
        // PLAN-VOICE-HANDS 35: an answer made for a talk the user went on with was not spoken: the log says so, so a
        // line above it is not read as said.
        if (lead) this.logTurn("", "dropped", "the answer above was not said: the user went on talking");
        break;
      case "speaking":
        this.state = "speaking";
        if (typeof e.text === "string") {
          this.said = e.text;
          this.#spokeNow(e.text);
          this.lines = withLine(this.lines, "jagnar", e.text);
        }
        break;
      case "assistant_view":
        this.viewAsk = { view: viewAskOf(e as { view?: unknown; show?: unknown }), at: Date.now() };
        break;
      case "out_level":
        this.outLevel = Number(e.v ?? 0);
        break;
      case "spoke":
        this.outLevel = 0;
        // Cut in on (B2): what it had not said yet, so it can go on when the user wants.
        if (e.interrupted && typeof e.unsaid === "string" && e.unsaid.trim()) this.unsaid = e.unsaid.trim();
        break;
      case "nothing":
        // A quiet spell while dictating into a chat box: not the end of a talk with the voice.
        if (this.dictation) {
          this.state = "idle";
          this.listenWhy = "";
          this.level = 0;
          break;
        }
        if (this.history.length) void this.learn();
        this.history = [];
        this.unsaid = "";
        this.found = [];
        this.endFinds();
        // A question not answered before the talk ended is a no; a worker's approval card waits for its answer.
        if (this.pending?.act !== "approval" && this.pending?.act !== "question") this.pending = null;
        this.state = "idle";
        this.listenWhy = "";
        this.level = 0;
        break;
      case "idle":
        this.state = "idle";
        this.listenWhy = "";
        this.level = 0;
        break;
      case "muted":
        this.state = e.on ? "muted" : "idle";
        if (this.status) this.status.muted = !!e.on;
        break;
      case "off":
        this.state = "off";
        this.listenWhy = "";
        void this.refresh();
        break;
      case "lesson": {
        // K4: a lesson started, is being written, or ended; the written skill is said once.
        const st = String(e.state ?? "");
        if (st === "watching") this.lesson = (e.lesson as Lesson) ?? { id: "", secs: 0, lines: 0 };
        else this.lesson = null;
        if (lead && (st === "written" || st === "failed") && typeof e.say === "string" && e.say)
          void this.speak(e.say, false).catch(() => {});
        break;
      }
      case "do_confirm":
        // Voice hands step 5: every level-2 question and its answer go into the voice log.
        if (lead)
          this.logTurn(this.heard, "confirm", `asked: ${String(e.question ?? "")} answer: ${String(e.answer ?? "")}`);
        break;
      case "do": {
        // V3: a job on the screen told a step; a question waits for the user's yes or no in words.
        const job = e as unknown as ScreenJob;
        const ended = job.state === "done" || job.state === "stopped" || job.state === "failed";
        if (lead && ended && this.#jobLogged !== job.id)
          this.logTurn("", `job ${job.state}`, `${job.goal}${job.say ? ` (${job.say})` : ""}, ${job.steps} steps`);
        if (ended) this.#jobLogged = job.id;
        this.doing = ended ? null : job;
        if (lead && job.state === "failed" && job.stuck) this.#screenStuck(job);
        if (job.state === "asking") this.pending = { act: "screen", target: job.goal, question: String(job.say ?? "") };
        else if (this.pending?.act === "screen") this.pending = null;
        break;
      }
      case "online_failed": {
        // One listener at a time: the online one failed, so nothing was heard. Say why and how to switch (at most
        // once a minute), in words the user can answer with "Hey Jagnar, use this computer's listener".
        const who = e.provider === "deepgram" ? "Deepgram" : "Groq";
        const why = String(e.msg ?? "");
        const reason = /\b40[13]\b/.test(why)
          ? "the key was refused"
          : /\b429\b/.test(why)
            ? "its free limit is used up for now"
            : "it could not be reached";
        this.error = `Online hearing with ${who} did not work (${why}).`;
        if (lead && Date.now() - this.#lastOnlineNote > 60_000) {
          this.#lastOnlineNote = Date.now();
          void this.speak(
            `I could not hear you through ${who}: ${reason}. Say Hey Jagnar, use this computer's listener, to switch, or check the key in Settings, Voice.`,
            false,
          ).catch(() => {});
        }
        break;
      }
      case "check_offer":
        this.checkOffer = { mic: String(e.mic ?? ""), speaker: String(e.speaker ?? "") };
        break;
      case "watch_fixed":
        this.watchNote = { issue: String(e.issue ?? ""), say: String(e.say ?? "") };
        break;
      case "watch":
        // Jagnar's own settings are fixed in the core ("watch_fixed"); the microphone's level is the system's: asked.
        if (e.issue === "clipping") {
          this.watchNote = {
            issue: "clipping",
            say: "Your microphone keeps cutting off your voice: it is set too loud. Shall I turn it down by 6 dB?",
            changeDb: -6,
          };
          if (lead)
            void invoke("voice_notice", {
              text: "Your microphone is set too loud. Open Settings, Voice to turn it down.",
            }).catch(() => {});
        }
        break;
      case "error":
        this.error = String(e.msg ?? "");
        // A helper's error (a speaker that would not open: the face moved and nothing was heard) is kept in the voice log.
        if (lead && this.error) this.logTurn("", "error", this.error);
        if (e.fatal) {
          this.state = "off";
          this.progress = null;
          void this.refresh();
        }
        break;
    }
    for (const fn of this.handlers) fn(e);
  }

  async refresh(): Promise<void> {
    try {
      this.status = await callThisPc<VoiceStatus>("voice_status", {});
      // Who can talk here (a Gemini or Cloudflare key, Claude Code) decides Automatic; read once in the background.
      if (this.status.settings.on && this.have.claude === undefined) void this.thinkers().catch(() => {});
    } catch (e) {
      this.error = plainGate(String(e));
    }
  }

  get on(): boolean {
    return !!this.status?.settings.on;
  }

  get ready(): boolean {
    return !!this.status?.running && this.state !== "off" && this.state !== "setup" && this.state !== "starting";
  }

  async set(values: Partial<VoiceSettings>): Promise<void> {
    this.error = "";
    // Keep listening switched by hand or by voice is the user's: kept until they end it (owner 2026-12-22).
    if (values.stay !== undefined && values.stay_by === undefined) {
      values = { ...values, stay_by: values.stay ? "user" : "" };
      this.keep.userSwitched();
    }
    try {
      this.status = await callThisPc<VoiceStatus>("voice_set", { values });
      if (values.on === true && !this.status.running) this.state = "setup";
    } catch (e) {
      this.error = plainGate(String(e));
    }
  }

  /** Keep listening by itself (owner 2026-12-22): wakes, talk and chats run by voice; used by the main window only. */
  keep = new KeepListening();
  /** "I'll keep listening.", said with the next thing it says (not over the user's words). */
  #keepLine = "";

  async #keepSwitch(sw: KeepSwitch | null, quiet = false): Promise<void> {
    if (!sw) return;
    await this.set({ stay: sw.stay, stay_by: sw.by });
    this.logTurn("", "keep listening", sw.log);
    if (sw.stay) this.#keepLine = quiet ? "" : sw.say;
    else {
      this.#keepLine = "";
      if (this.ready) void this.speak(sw.say, false).catch(() => {});
    }
  }

  /** "Hey Jagnar" was heard: called three times in five minutes, keep listening goes on by itself. */
  keepWake(): Promise<void> {
    return this.#keepSwitch(this.keep.wake(!!this.status?.settings.stay));
  }

  /** A turn meant for the voice: the ten quiet minutes count from here. */
  keepTalk(): void {
    this.keep.talk();
  }

  /** The voice passed words on to a chat or handed a job over: keep listening holds until it ends. */
  keepJobStart(): Promise<void> {
    return this.#keepSwitch(this.keep.jobStart(!!this.status?.settings.stay));
  }

  keepJobEnd(): void {
    this.keep.jobEnd();
  }

  /** Chats and jobs the voice ran that are working now: the face shows it is busy while any is (owner 2026-12-22). */
  chatsWorking = $state(0);

  /** The turn of a chat or job the voice ran began. */
  chatBegan(): void {
    this.keep.jobBegan();
    this.chatsWorking++;
  }

  /** That turn ended (or its chat went away while working). */
  chatEnded(): void {
    this.chatsWorking = Math.max(0, this.chatsWorking - 1);
  }

  /** The chat's microphone is dictating: the listener is used, but it is not the voice (no face, no talk lines, no
   * listening sign), as in other editors (owner 2026-12-22). */
  listenWhy = $state("");
  get dictation(): boolean {
    return this.listenWhy.startsWith("dictate:");
  }

  /** Looked at now and then: the voice's own keep listening ends after ten quiet minutes (the user's never does). */
  async keepTick(): Promise<void> {
    const st = this.status?.settings;
    if (!this.keep.tick(!!st?.stay, st?.stay_by ?? "")) return;
    // Switched in another window meanwhile (Settings): read again before deciding.
    await this.refresh();
    const now = this.status?.settings;
    await this.#keepSwitch(this.keep.tick(!!now?.stay, now?.stay_by ?? ""));
  }

  /** PLAN-VOICE-HANDS 23: forgets one learned answer (by its heard form), or all of them with none given. */
  forgetFoundName(heard?: string): Promise<void> {
    const list = this.status?.settings.found_names ?? [];
    return this.set({ found_names: heard === undefined ? [] : list.filter((p) => p.heard !== heard) });
  }

  /** PLAN-VOICE-HANDS 30: forgets one learned place answer (by its kind), or all of them with none given. */
  forgetPlace(kind?: string): Promise<void> {
    const list = this.status?.settings.places ?? [];
    return this.set({ places: kind === undefined ? [] : list.filter((p) => p.kind !== kind) });
  }

  /** The learned place answers, for every turn's prompt (PLAN-VOICE-HANDS 30). */
  placesLine(): string {
    return placesForVoice(this.status?.settings.places);
  }

  /** The talk ended: what was found in it is forgotten, and a "which one" question left unanswered is dropped. */
  endFinds(): void {
    this.known = [];
    this.lastAdded = null;
    this.#lastTask = null;
    this.#placeHeld = null;
    this.#added = [];
    this.#addTried = false;
    this.#held = null;
    this.#projectSaid.clear();
    this.findAsk = null;
    if (
      this.pending?.act === "question" &&
      (this.pending.target === FIND_ASK || this.pending.target === PLACE_ASK) &&
      !this.pending.session
    )
      this.pending = null;
  }

  /** PLAN-VOICE-HANDS 26: the last note, reminder or task the voice added in this talk ("no, remove it" takes it
   * back); forgotten when the talk ends. */
  lastAdded: Added | null = null;
  /** What was really added in this talk (one line each, with its id), and whether an add was tried at all. */
  #added: { id: string; line: string }[] = [];
  #addTried = false;
  /** PLAN-VOICE-HANDS 30: the last reminder or task added, as This PC keeps it, and the judge's kind of thing for it
   * ("place" moves it, and a move is learned under that kind). */
  #lastTask: (Task & { placeKind?: string }) | null = null;
  /** A reminder or task held while the user is asked "with the project, or on its own". */
  #placeHeld: { r: Extract<AddReply, { do: "remind" | "task_add" }>; options: string[] } | null = null;

  /** The line every turn's prompt carries about what was added in this talk (Jagnar's own record). */
  addedLine(): string {
    return addedForVoice(
      this.#added.map((a) => a.line),
      this.#addTried,
    );
  }

  /**
   * A project the voice opened in this talk counts as found, and is studied quietly at once (a kept summary that still
   * holds costs no model call), so "tell me about it" is answered from what Jagnar knows, never from the name alone
   * (live check 2026-12-22: an opened project was described from its name by a talker that had nothing else).
   */
  knowOpened(id: string, name: string): void {
    const item: FoundItem = { kind: "project", id, name };
    const key = findKey(name);
    this.#know(item, key);
    void this.#studied(item, key, `opened ${name}`, true).catch(() => {});
  }
  /** A task that runs by itself (or on another machine), held until the user's clear yes, and when it was asked. */
  #held: { task: NewTask; at: number; where: string; placeKind?: string } | null = null;

  /** An adding turn's own words to the user: logged with what was done (and its id), kept in the talk, and said. */
  #addSays(
    heard: string,
    route: string,
    logged: string,
    say: string,
    listen: boolean,
  ): { say: string; listen: boolean } {
    this.logTurn(heard, route, logged);
    const last = this.history.at(-1);
    if (last && last.user === heard) last.said = say;
    else this.history = [...this.history, { user: heard, said: say }].slice(-TALK_KEPT);
    return { say, listen };
  }

  /**
   * PLAN-VOICE-HANDS 26 (owner 2026-12-22): a note suggestion, a reminder or a task the voice was asked for, added on
   * This PC with the same calls as the Memory and Tasks pages; or the last one taken back. Low risk: no yes, the voice
   * says what it added. A task that runs by itself or on another machine is asked about once first (step 4 level 1),
   * and added on the yes (addAnswer). A name this talk has not found is never guessed: nothing is added and it says so.
   * Gives the words to say and whether an answer is awaited.
   */
  async add(
    r: Exclude<AddReply, { do: "plan" }>,
    heard = "",
    now = Date.now(),
    why = "",
  ): Promise<{ say: string; listen: boolean }> {
    if (r.do === "take_back") return this.#takeBack(heard);
    if (r.do === "place") return this.#place(r.about, heard);
    this.#addTried = true;
    const found = aboutOf(r.about, this.#knownAll());
    const missing = found.missing;
    let item = found.item;
    // PLAN-VOICE-HANDS 30: it could go either way: the user's learned answer for this kind decides, else they are
    // asked once (the held reply is added on the answer, placeAnswer).
    const askId = projectIdOf(item);
    if ((r.do === "remind" || r.do === "task_add") && r.place === "ask" && askId) {
      const learned = placeLearned(this.status?.settings.places, r.place_kind);
      const name = this.#projectName(askId, item);
      if (!learned) {
        const { question, options } = placeQuestion(r.do === "remind" ? "reminder" : "task", name);
        this.#placeHeld = { r: { ...r, place: undefined }, options };
        this.pending = { act: "question", target: PLACE_ASK, question, options };
        return this.#addSays(
          heard,
          r.do,
          `asked where${r.place_kind ? ` ("${r.place_kind}")` : ""}: ${question}`,
          question,
          true,
        );
      }
      if (learned === "own") item = undefined;
      why += `, ${whereWords(learned === "own" ? null : name)} as learned for "${r.place_kind}"`;
    }
    // A reminder needs no item: one about a name not found is added without the link (live check 2026-12-22).
    if (missing && r.do !== "remind")
      return this.#addSays(
        heard,
        r.do,
        `"${missing}" is not found in this talk: nothing added`,
        `I have not found ${missing} in this talk yet. Name it once more and I will look it up.`,
        true,
      );
    const projectId = projectIdOf(item);
    const where = whereWords(projectId ? this.#projectName(projectId, item) : null);
    const placeKind = r.do === "remind" || r.do === "task_add" ? r.place_kind : undefined;
    const of =
      (item
        ? `, about ${item.kind} ${item.name}`
        : missing
          ? `, "${missing}" not found in this talk: not linked`
          : "") + why;
    try {
      if (r.do === "note_add") {
        const e = await callThisPc<{ id: string; title: string }>("memory_save", {
          entry: noteEntry(r.title, r.body, projectId),
        });
        this.lastAdded = { kind: "note", id: e.id, title: e.title };
        this.#added = [...this.#added, { id: e.id, line: `note suggestion "${e.title}" (waits for Keep)` }];
        return this.#addSays(
          heard,
          r.do,
          `added note suggestion "${e.title}" (id ${e.id})${of}, waiting for Keep`,
          addedSay("note", e.title, "", ""),
          false,
        );
      }
      const schedule = scheduleOf(r.at, r.repeat, now);
      if (r.do === "remind") {
        if (!schedule || schedule.kind === "manual")
          return this.#addSays(
            heard,
            r.do,
            `no time read from "${r.at}": asked when`,
            `When shall I remind you about ${r.text}?`,
            true,
          );
        return this.#addTask(heard, "remind", reminderTask(r.text, schedule, projectId), of, now, where, placeKind);
      }
      if (!schedule)
        return this.#addSays(
          heard,
          r.do,
          `no time read from "${r.at}" "${r.repeat}": asked when`,
          `When shall the task ${r.title} run?`,
          true,
        );
      const task = voiceTask(r.title, r.what, schedule, projectId);
      if (runsByItself(schedule) || r.elsewhere) {
        const first = schedule.kind === "once" ? schedule.at : schedule.kind === "every" ? schedule.from : null;
        const question = taskQuestion(r.title, whenWords(first, now), repeatWords(schedule), r.elsewhere);
        this.#held = { task, at: now, where, placeKind };
        this.pending = { act: "add", target: r.title, question };
        return this.#addSays(heard, r.do, `asked first${of}: ${question}`, question, true);
      }
      return this.#addTask(heard, "task_add", task, of, now, where, placeKind);
    } catch (e) {
      const why = e instanceof Error ? e.message : String(e);
      return this.#addSays(heard, r.do, `not added: ${why}`, `I could not add that: ${why}`, false);
    }
  }

  /** The user's answer to "Shall I add the task ...": added on a yes within ADD_YES_MS (step 5); the words to say. */
  async addAnswer(yes: boolean, heard = "", now = Date.now()): Promise<string> {
    const held = this.#held;
    this.#held = null;
    if (!held) return "That question has gone, so nothing was added.";
    const title = held.task.title ?? "";
    if (now - held.at > ADD_YES_MS)
      return this.#addSays(
        heard,
        "task_add",
        `yes came too late: "${title}" not added`,
        "That question timed out, so I did not add the task.",
        false,
      ).say;
    if (!yes) return this.#addSays(heard, "task_add", `no: "${title}" not added`, "OK, I did not add it.", false).say;
    try {
      return (await this.#addTask(heard, "task_add", held.task, " (after a yes)", now, held.where, held.placeKind)).say;
    } catch (e) {
      const why = e instanceof Error ? e.message : String(e);
      return this.#addSays(heard, "task_add", `not added: ${why}`, `I could not add that: ${why}`, false).say;
    }
  }

  /** A reminder or task added to This PC's list (as the Tasks page adds it), kept as the last added. */
  async #addTask(
    heard: string,
    route: string,
    task: NewTask,
    of: string,
    now: number,
    where = "",
    placeKind?: string,
  ): Promise<{ say: string; listen: boolean }> {
    const t = await callThisPc<Task>("tasks_add", { task });
    const kind = t.kind === "reminder" ? "reminder" : "task";
    this.lastAdded = { kind, id: t.id, title: t.title };
    this.#lastTask = { ...t, placeKind };
    const when = whenWords(t.nextAt, now);
    const repeat = repeatWords(t.schedule);
    const line = `${kind} "${t.title}"${when ? `, ${when}` : ""}${repeat ? `, ${repeat}` : ""}`;
    this.#added = [...this.#added, { id: t.id, line }];
    return this.#addSays(
      heard,
      route,
      `added ${kind} "${t.title}" (id ${t.id})${when ? `, ${when}` : ""}${repeat ? `, ${repeat}` : ""}${where ? `, ${where}` : ""}${of}`,
      addedSay(kind, t.title, when, repeat, where),
      false,
    );
  }

  /** "No, remove it" right after adding: the last added in this talk is removed (once). */
  async #takeBack(heard: string): Promise<{ say: string; listen: boolean }> {
    const last = this.lastAdded;
    if (!last)
      return this.#addSays(
        heard,
        "take_back",
        "nothing added in this talk to take back",
        "There is nothing I added just now to take back.",
        false,
      );
    try {
      if (last.kind === "note") await callThisPc("memory_delete", { id: last.id });
      else await callThisPc("tasks_remove", { id: last.id });
    } catch (e) {
      const why = e instanceof Error ? e.message : String(e);
      return this.#addSays(
        heard,
        "take_back",
        `could not remove ${last.kind} ${last.id}: ${why}`,
        `I could not remove it: ${why}`,
        false,
      );
    }
    this.lastAdded = null;
    this.#lastTask = null;
    this.#added = this.#added.filter((a) => a.id !== last.id);
    return this.#addSays(
      heard,
      "take_back",
      `removed ${last.kind} "${last.title}" (id ${last.id})`,
      `OK, I removed the ${last.kind} ${last.title}.`,
      false,
    );
  }

  /** A project's name as this talk knows it (a plan's item names the plan, so its project is looked for). */
  #projectName(projectId: string, item: FoundItem | undefined): string {
    if (item?.kind === "project") return item.name;
    return this.known.find((k) => k.kind === "project" && k.id === projectId)?.name ?? item?.name ?? "";
  }

  /**
   * PLAN-VOICE-HANDS 30 (owner 2026-12-22): the user's answer to "Shall I put this with X, or keep it on its own?":
   * the held reminder or task is added there, and the answer is learned under the judge's kind of thing (no question
   * next time). An answer naming neither choice asks again. Gives the words to say and whether an answer is awaited.
   */
  async placeAnswer(answer: string, heard = "", now = Date.now()): Promise<{ say: string; listen: boolean }> {
    const held = this.#placeHeld;
    const asked = this.pending?.act === "question" && this.pending.target === PLACE_ASK ? this.pending : null;
    if (!held || !asked)
      return this.#addSays(
        heard,
        "place",
        "no place question waiting",
        "That question has gone, so nothing was added.",
        false,
      );
    const place = placePicked(answer, held.options);
    if (!place)
      return this.#addSays(
        heard,
        "place",
        `answer unclear ("${answer}"), asked again`,
        `Sorry, I did not catch that. ${asked.question}`,
        true,
      );
    this.pending = null;
    this.#placeHeld = null;
    const kind = held.r.place_kind;
    if (kind) void this.set({ places: withPlace(this.status?.settings.places, { kind, place }) }).catch(() => {});
    const r = place === "own" ? { ...held.r, about: "" } : held.r;
    return this.add(
      r,
      heard,
      now,
      ` (answered: ${place === "own" ? "on its own" : "with the project"}${kind ? `; kept for "${kind}"` : ""})`,
    );
  }

  /**
   * PLAN-VOICE-HANDS 30: "no, put it with X" or "keep it on its own" right after adding: the last reminder or task is
   * moved (tasks_update, as the Tasks page edits it), logged with its id, and the move is learned under its kind.
   */
  async #place(about: string, heard: string): Promise<{ say: string; listen: boolean }> {
    const last = this.lastAdded;
    const task = this.#lastTask;
    if (!last || !task || task.id !== last.id)
      return this.#addSays(
        heard,
        "place",
        "nothing added in this talk to move",
        last?.kind === "note"
          ? "I can only move a reminder or a task. Say remove it if the note is wrong."
          : "There is no reminder or task I added just now to move.",
        false,
      );
    const { item, missing } = aboutOf(about, this.#knownAll());
    if (missing)
      return this.#addSays(
        heard,
        "place",
        `"${missing}" is not found in this talk: ${last.kind} ${last.id} not moved`,
        `I have not found ${missing} in this talk yet. Name it once more and I will look it up.`,
        true,
      );
    const projectId = projectIdOf(item);
    if (item && !projectId)
      return this.#addSays(
        heard,
        "place",
        `${item.kind} ${item.name} is not a project: ${last.kind} ${last.id} not moved`,
        `${item.name} is not a project, so I left the ${last.kind} where it is.`,
        false,
      );
    const where = whereWords(projectId ? this.#projectName(projectId, item) : null);
    if ((task.projectId ?? null) === projectId)
      return this.#addSays(
        heard,
        "place",
        `${last.kind} "${last.title}" (id ${last.id}) already ${where}`,
        `The ${last.kind} ${last.title} is already ${where}.`,
        false,
      );
    try {
      const moved = await callThisPc<Task>("tasks_update", { id: task.id, task: movedTask(task, projectId) });
      this.#lastTask = { ...(moved ?? { ...task, projectId }), placeKind: task.placeKind };
    } catch (e) {
      const why = e instanceof Error ? e.message : String(e);
      return this.#addSays(
        heard,
        "place",
        `could not move ${last.kind} ${last.id}: ${why}`,
        `I could not move it: ${why}`,
        false,
      );
    }
    const kind = task.placeKind;
    if (kind)
      void this.set({
        places: withPlace(this.status?.settings.places, { kind, place: projectId ? "project" : "own" }),
      }).catch(() => {});
    return this.#addSays(
      heard,
      "place",
      `moved ${last.kind} "${last.title}" (id ${last.id}) ${where}${kind ? `; kept for "${kind}"` : ""}`,
      `OK, the ${last.kind} ${last.title} is now ${where}.`,
      false,
    );
  }

  /**
   * PLAN-VOICE-HANDS 26: "write a plan for X in project Y" goes to the worker as a job in the found project (or the
   * open one), as other work does; the voice never writes plans itself. The worker starts inside the project, so only a
   * worker allowed project details takes it (PLAN-VOICE-HANDS 25: the paid agent by default, not the free models): the
   * other seat when the chosen one is not allowed, else it is said. The folder and kept summary go with it. Gives the project, the brief and the seat, or the words to say when it cannot be handed over.
   */
  planHandOff(
    r: Extract<AddReply, { do: "plan" }>,
    open: { id: string; name: string } | null,
    chosen: WorkerSeat | { none: string } = this.seat(),
    have: WorkHave = this.workHave(),
  ): { projectId: string; brief: string; seat: WorkerSeat } | { say: string } {
    const { item, missing } = aboutOf(r.about, this.#knownAll());
    if (missing)
      return { say: `I have not found ${missing} in this talk yet. Name it once more and I will look it up.` };
    const projectId = projectIdOf(item) ?? open?.id ?? "";
    if (!projectId) return { say: "Which project is the plan for? Name it and I will look it up." };
    if (!("kind" in chosen)) return { say: `I cannot hand this over: ${chosen.none}` };
    // The worker starts inside the project folder, so only a worker allowed project details may take it.
    const seat = projectSeat(chosen, projectModelsOf(this.status?.settings), have);
    if (!("kind" in seat)) {
      this.logTurn(r.job, "plan", `not handed over: ${seat.none}`);
      return { say: `I cannot hand this over: ${seat.none}` };
    }
    const found = this.known.find((k) => k.kind === "project" && k.id === projectId);
    const name = found?.name ?? item?.name ?? (open?.id === projectId ? open.name : projectId);
    const job = planJob(r.job, { name, folder: found?.folder ?? found?.detail, summary: found?.summary }, true);
    const brief = workerBrief({ job, why: "plan", talk: this.history, windows: this.lastWindows });
    const carried = found?.summary ? "with its folder and summary" : "with its folder";
    const swapped = seat.kind === chosen.kind ? "" : ` (${chosen.name} is not allowed project details)`;
    this.logTurn(r.job, "plan", `${sentLine(seat, "plan")}: project ${name} (id ${projectId}), ${carried}${swapped}`);
    return { projectId, brief, seat };
  }

  /** PLAN-VOICE-HANDS 16: forgets one judge note (by when it was written), or all of them with no time given. */
  forgetNote(at?: number): Promise<void> {
    const notes = this.status?.settings.notes ?? [];
    return this.set({ notes: at === undefined ? [] : notes.filter((n) => n.at !== at) });
  }

  #lastOnlineNote = 0;

  /** The chat's microphone: works with the voice on or off (off, it starts just for this and stops after). */
  dictate(why: string): Promise<void> {
    return callThisPc<void>("voice_dictate", { why });
  }

  /** An online listener's key on This PC (kept with the model keys, in the system's credential store). */
  async hasKey(provider: VoiceKey): Promise<boolean> {
    return callThisPc<boolean>("model_key_has", { endpoint: provider }).catch(() => false);
  }

  async setKey(provider: VoiceKey, key: string): Promise<void> {
    await callThisPc<void>("model_key_set", { endpoint: provider, key });
  }

  /** What it said aloud in the last half minute: words heard back that match one are its own (self-echo). */
  #spoken: { text: string; at: number }[] = [];
  #spokeNow(text: string): void {
    const t = Date.now();
    this.#spoken = [...this.#spoken.filter((x) => t - x.at < OWN_WORDS_MS), { text, at: t }].slice(-6);
  }

  /** A turn's handling ended: when nothing was spoken for it a moment later (still "waiting", the same turn), the helper
   *  is told the turn is over with nothing said; it waits up to ten minutes for an answer otherwise, and "Thinking…"
   *  stayed in Settings, Voice (Zorin 2026-12-30). The moment lets a reply just sent start speaking first. */
  settleTurn(turn: number) {
    setTimeout(() => {
      if (this.turn !== turn || this.state !== "waiting") return;
      const thenListen = !!this.status?.settings.stay;
      void callThisPc<void>("voice_speak", { text: "", thenListen, id: `t${turn}-end` }).catch(() => {});
    }, 3000);
  }

  listen(why: string): Promise<void> {
    return callThisPc<void>("voice_listen", { why });
  }

  /** M3: `tone` is how it is said (one of TONES; "" = plain). */
  speak(text: string, thenListen: boolean, id = String(Date.now()), tone: Tone | "" = ""): Promise<void> {
    if (this.#keepLine) {
      text = `${this.#keepLine} ${text}`;
      this.#keepLine = "";
    }
    this.said = text.replace(/[*_#`>]/g, "").trim();
    this.lines = withLine(this.lines, "jagnar", this.said);
    this.#spokeNow(this.said);
    return callThisPc<void>("voice_speak", { text, thenListen, id, ...(tone ? { tone } : {}) });
  }

  stop(): Promise<void> {
    return callThisPc<void>("voice_stop", {});
  }

  mute(on: boolean): Promise<void> {
    return callThisPc<void>("voice_mute", { on });
  }

  /** The first event that matches, or an error after `ms`. */
  private waitFor(match: (e: VoiceEvent) => boolean, ms: number): Promise<VoiceEvent> {
    return new Promise((resolve, reject) => {
      const timer = setTimeout(() => {
        stop();
        reject(new Error("The voice did not answer. Is it on?"));
      }, ms);
      const stop = this.onEvent((e) => {
        if (match(e)) {
          clearTimeout(timer);
          stop();
          resolve(e);
        }
      });
    });
  }

  /** "Look into it": a read-only helper answers a question about files and folders, without the screen. */
  async look(question: string, words = ""): Promise<{ say: string }> {
    const code = this.status?.settings.speak_lang || "en";
    const language = SPEAK_LANGS.find(([c]) => c === code)?.[1] ?? "English";
    this.working = "Looking into it…";
    // Quiet while it works; only a long wait is said, first at about 30 s, then every 30 to 50 s (owner 2026-12-06).
    let timer: ReturnType<typeof setTimeout> | undefined;
    const later = (first: boolean) => {
      timer = setTimeout(() => {
        if (!this.working) return;
        void this.speak(first ? "I'm still looking into it." : "Still looking, almost there.", false).catch(() => {});
        later(false);
      }, stillLookingAfter(first));
    };
    later(true);
    try {
      return await callThisPc<{ say: string }>("voice_look", {
        question,
        words: words || question,
        language,
        claudeModel: this.#paidTalkModel(),
      });
    } finally {
      clearTimeout(timer);
      this.working = "";
    }
  }

  /** One step of the voice check ("quiet", "voice", "echo", "talk_over", "advise", "reset"): its answer. */
  async check(step: string): Promise<VoiceEvent> {
    const done = this.waitFor((e) => e.ev === "check" && e.step === step && e.state !== "started", 60_000);
    await callThisPc<void>("voice_check", { step });
    return done;
  }

  /** The system's microphone level (only after the user said yes): changed by changeDb, or set to setDb (undo). */
  async micLevel(a: { changeDb?: number; setDb?: number }): Promise<VoiceEvent> {
    const done = this.waitFor((e) => e.ev === "mic_level", 15_000);
    await callThisPc<void>("voice_mic_level", a);
    return done;
  }

  /** A finished check applied: its settings now and kept for this microphone + speaker pair. */
  async checkApply(a: {
    mic: string;
    speaker: string;
    values: Record<string, unknown>;
    numbers: Record<string, unknown>;
  }): Promise<void> {
    this.status = await callThisPc<VoiceStatus>("voice_check_apply", { ...a, when: new Date().toISOString() });
    this.checkOffer = null;
  }

  /** The talk so far ("Hey Jagnar" and its follow-ups), so a follow-up question is understood; cleared when quiet. */
  history: { user: string; said: string }[] = [];
  /** What it was saying when the user cut in and has not said yet (B2); cleared when it goes on or the talk ends. */
  unsaid = "";
  /** The helper's number for the user's latest talk (a new one when they go on talking before the answer). */
  turn = 0;
  /** A2: files found by voice just now, so "open the second one" can be done. */
  found: string[] = [];
  /** PLAN-VOICE-HANDS 23: projects, plans, tasks, reminders and notes found in this talk, with the heard form each was
   * found by: not looked up again, and a short line each in the following turns' prompts. Cleared when the talk ends. */
  known: (FoundItem & { key: string })[] = [];
  /** The project the user works in (set by the chat before each turn): counts as found for adding (Windows log 2026-12-22). */
  openProject: { id: string; name: string } | null = null;

  /** What was found in this talk, with the open project when it is not among it. */
  #knownAll(): (FoundItem & { key?: string })[] {
    const o = this.openProject;
    if (!o || this.known.some((k) => k.kind === "project" && k.id === o.id)) return this.known;
    return [...this.known, { kind: "project", id: o.id, name: o.name }];
  }
  /** The "which one did you mean" question asked now: the heard form, the user's words then, and the choices. */
  findAsk: { key: string; words: string; items: FoundItem[]; labels: string[] } | null = null;
  /** A2: a change the voice asked the user about (yes/no in words); done only on their yes. */
  pending: {
    act:
      | PcAct
      | "screen"
      | "approval"
      | "question"
      | "add"
      | "chat_voice"
      | "chat_send"
      | "setting_change"
      | "machine_run";
    target: string;
    question: string;
    /** A chat's ask read aloud (voiceAsks.ts): the chat, a second yes still needed, a card's choices. */
    session?: string;
    risky?: boolean;
    options?: string[];
  } | null = null;
  /** PLAN-VOICE-HANDS J: the chat the voice follows (reads its answers, may act as its voice), or null. */
  chatFollow = $state<Follow | null>(null);
  /** What the followed chat's box holds now (kept up to date by its pane), for the models. */
  box = "";
  /** V3: the job on the screen now, or null. */
  doing = $state<ScreenJob | null>(null);
  /** K4: the lesson going on now ("watch me"), or null. */
  lesson = $state<Lesson | null>(null);

  /** The user's speaking language as a name ("English"). */
  languageName(): string {
    const code = this.status?.settings.speak_lang || "en";
    return SPEAK_LANGS.find(([c]) => c === code)?.[1] ?? "English";
  }

  /** V3: starts a job on the screen (look, act, look until the goal is met), in the user's speaking language. */
  async doOnScreen(
    goal: string,
    skill = "",
    reader = this.status?.settings.screen_reader ?? "",
    carry?: { why: string; story: string[] },
  ): Promise<ScreenJob> {
    const read = screenReaderArgs(reader, this.have.models);
    // PLAN-LIVE-MODE step 14: Gemini Live as the job's eyes. The key is asked each time: one added since counts.
    const on = appSettings.value.screenLiveEyes !== false;
    const key =
      on &&
      read.via === "auto" &&
      (await callThisPc<boolean>("model_key_has", { endpoint: "gemini" }).catch(() => false)) === true;
    const live = liveEyes(on, key, read.via);
    const job = await callThisPc<ScreenJob>("voice_do", {
      goal,
      skill,
      language: this.languageName(),
      ...read,
      ...(live ? { live: true } : {}),
      // PLAN-VOICE-HANDS 8: read by the voice's own side with the paid agent as worker: a stuck job is handed over.
      handoff: screenHandOff(reader, this.seat()),
      ...(carry ? { carry } : {}),
    });
    if (live) this.#tellLiveNotice();
    return (this.doing = job);
  }

  /** A free Gemini key: said once, with the first screen job Gemini Live sees. */
  #tellLiveNotice(): void {
    const paid = appSettings.value.brain.providers.find((p) => p.id === "gemini")?.plan === "paid";
    if (paid || liveNoticeSeen()) return;
    this.liveNotice = true;
    // The notice is on the face: shown when hidden.
    this.viewAsk = { view: "show", at: Date.now() };
  }

  /** The notice was read: not shown again. */
  closeLiveNotice(): void {
    keepLiveNoticeSeen();
    this.liveNotice = false;
  }

  /** When the paid agent last hit its usage limit (ms; 0 = not lately), told by the chat. */
  paidLimitAt = 0;

  /** What This PC has for work (the paid agent, its limit, free models). */
  workHave(): WorkHave {
    const p = this.have.claude === false ? undefined : paidAgent();
    return {
      paid: p ? { id: p.id, name: p.name } : undefined,
      paidLimited: paidLimited(this.paidLimitAt),
      free: appSettings.value.brain.models.length > 0,
    };
  }

  /** Who gets a handed-off job now, or why nobody can. */
  seat(): WorkerSeat | { none: string } {
    const s = this.status?.settings;
    return workerSeat(
      workSettings(s, this.have.claude !== false).worker,
      judgeOf(s, this.#talkHave, this.#strong),
      this.workHave(),
    );
  }

  /** A screen job got stuck: the paid agent reads the screen and goes on from what was tried. */
  #screenStuck(job: ScreenJob): void {
    const seat = this.seat();
    if (!("kind" in seat) || seat.kind !== "paid") return;
    const why = job.stuck as "failed_twice" | "no_progress" | "long";
    void this.speak(handOffSay(why, seat), false).catch(() => {});
    this.logTurn("", "work", sentLine(seat, why));
    const take = stuckTakeOver(job.goal, why, job.story);
    void this.doOnScreen(take.goal, job.skill?.name ?? "", "claude:sonnet", take.carry).catch((e) =>
      this.speak(e instanceof Error ? e.message : String(e), false).catch(() => {}),
    );
  }

  /** K4: starts a lesson on This PC: Jagnar notes what the user does until they say they are done. */
  startLesson(): Promise<Lesson> {
    return callThisPc<Lesson>("skills_watch_start", {}).then((l) => (this.lesson = l));
  }

  /** K4: the user's words during a lesson, kept as a note for the steps. */
  noteLesson(text: string): Promise<unknown> {
    return callThisPc("skills_watch_note", { text });
  }

  /** K4: ends the lesson; the steps are written on This PC and arrive as a suggested skill. */
  endLesson(name = ""): Promise<{ writing: boolean; lines: number }> {
    this.lesson = null;
    return callThisPc<{ writing: boolean; lines: number }>("skills_watch_stop", {
      name,
      language: this.languageName(),
      ...screenReaderArgs(this.status?.settings.screen_reader ?? "", this.have.models),
    });
  }

  /** K4: ends the lesson without writing anything. */
  cancelLesson(): Promise<unknown> {
    this.lesson = null;
    return callThisPc("skills_watch_cancel", {});
  }

  #skills = { at: 0, text: "" };
  #self = { at: 0, text: "" };

  /** PLAN-SELF 1: the core's "About this Jagnar" text, asked at most once a minute; "" when it cannot be read. */
  async selfBrief(): Promise<string> {
    if (Date.now() - this.#self.at < 60_000) return this.#self.text;
    try {
      const got = await callThisPc<{ text?: string } | null>("voice_self_brief", {});
      this.#self = { at: Date.now(), text: got?.text ?? "" };
    } catch {
      this.#self = { at: Date.now(), text: "" };
    }
    return this.#self.text;
  }

  /** The skills the user taught, as lines for the model (fetched at most once a minute). */
  async skillsForVoice(): Promise<string> {
    if (Date.now() - this.#skills.at < 60_000) return this.#skills.text;
    try {
      const lines = await callThisPc<string[]>("skills_voice", {});
      this.#skills = { at: Date.now(), text: lines.map((l) => `- ${l}`).join("\n") };
    } catch {
      this.#skills = { at: Date.now(), text: "" };
    }
    return this.#skills.text;
  }

  /**
   * The windows open on This PC now (owner 2026-12-04: asked to open a site in Vivaldi, the voice opened a second tab
   * of a page already open and then said it could not see the screen). A quick look without pictures or parts (a few
   * ms); empty when the screen cannot be read (no voice gate, Mac/Linux before their looks).
   */
  /** The windows seen by the last openWindows(), for the routing guard. */
  lastWindows: OpenWindow[] = [];

  async openWindows(): Promise<string> {
    this.lastWindows = [];
    try {
      const seen = await Promise.race([
        callThisPc<{ windows?: OpenWindow[] }>("voice_see", {
          maxSide: 0,
          windowsDeep: 0,
        }),
        new Promise<null>((done) => setTimeout(() => done(null), 800)),
      ]);
      this.lastWindows = seen?.windows ?? [];
      return windowLines(this.lastWindows);
    } catch {
      return "";
    }
  }

  /** V3: the user's yes or no to the job's question. */
  answerScreen(yes: boolean): Promise<{ taken: boolean }> {
    return callThisPc<{ taken: boolean }>(
      "voice_do_answer",
      this.heardMe === null ? { yes } : { yes, me: this.heardMe },
    );
  }

  /** Voice hands step 6: whether the job on the screen waits for a one-time code now. */
  wantsCode(): boolean {
    return this.doing?.state === "asking" && this.doing.code === true;
  }

  /**
   * Voice hands step 6: words said while a job waits for a one-time code go straight to the job (never to a model,
   * the voice's history or its log). Words with a piece of a code but no whole code: it says so and listens again;
   * words with no piece of one at all ("words") go on to be read by meaning.
   */
  async giveCode(text: string): Promise<"taken" | "words" | "other"> {
    try {
      const r = await callThisPc<{ taken: boolean; words?: boolean }>("voice_do_code", { text });
      if (r.taken) return "taken";
      // No piece of a code in the words ("no", "stop"): they are read by meaning as usual.
      if (r.words) return "words";
      void this.speak("That question has gone; the job ended.", false).catch(() => {});
    } catch (e) {
      void this.speak(e instanceof Error ? e.message : String(e), true).catch(() => {});
    }
    return "other";
  }

  /** V3: stops the job on the screen (the user said stop). */
  stopScreen(): Promise<{ stopped: boolean }> {
    this.doing = null;
    return callThisPc<{ stopped: boolean }>("voice_do_stop", {});
  }

  /** A2: runs one action on This PC (the window asked first for anything that changes something). */
  pc(act: PcAct, target: string): Promise<{ done?: string; found?: string[] }> {
    return callThisPc<{ done?: string; found?: string[] }>("voice_pc", { act, target });
  }

  /**
   * What words said after "Hey Jagnar" ask for, by their meaning (any language), in one model call: an answer said
   * out loud (the usual), reading the chat's replies aloud switched on or off, or a message the user wants in the
   * chat (written there, or work for the agent). Nothing goes to the chat unless the user asks for it.
   */
  /** S2: the thinking session starts while the user is still talking (woken by name or the microphone button). */
  warm(): void {
    // The warm session is started when the talker or the judge is the paid agent or the model on this computer.
    const s = this.status?.settings;
    if ([talkerOf(s, this.have), judgeOf(s, this.#talkHave, this.#strong)].some((t) => t === "claude" || t === "local"))
      void callThisPc<void>("voice_warm", {
        system: VOICE_SYSTEM,
        claudeModel: this.#paidTalkModel(),
        ...this.#thinker(),
      }).catch(() => {});
    // S5: the meaning model loads and reads the choices while the user is still talking.
    if (this.status?.settings.decide_here !== false)
      void callThisPc<void>("voice_meaning_warm", { choices: meaningChoices(actionsForVoice(), !!this.unsaid) }).catch(
        () => {},
      );
  }

  #meaningWaits = new Map<string, (e: VoiceEvent) => void>();

  /**
   * S5: what was said, decided on this computer when the match is sure (any language); null = ask the model. Never
   * while a yes/no question waits (that answer is the model's to read), and never longer than a moment.
   */
  async decideHere(text: string): Promise<VoiceReply | null> {
    const s = this.status?.settings;
    if (!s || s.decide_here === false || this.pending) return null;
    const id = `m${Date.now()}`;
    const stay = !!s.stay;
    const e = await new Promise<VoiceEvent | null>((done) => {
      const timer = setTimeout(() => {
        this.#meaningWaits.delete(id);
        done(null);
      }, 900);
      this.#meaningWaits.set(id, (ev) => {
        clearTimeout(timer);
        this.#meaningWaits.delete(id);
        done(ev);
      });
      callThisPc<void>("voice_meaning", {
        id,
        text,
        choices: meaningChoices(actionsForVoice(), !!this.unsaid),
        // Keep listening hears talk not meant for Jagnar: a clearer match there.
        ...(stay ? { min: 0.9, gap: 0.05 } : {}),
      }).catch(() => {
        clearTimeout(timer);
        this.#meaningWaits.delete(id);
        done(null);
      });
    });
    const pick = String(e?.pick ?? "");
    if (!e || !sureEnough(pick, Number(e.score ?? 0), Number(e.next_score ?? 0))) return null;
    return replyForPick(pick, s.speak_lang || "en", new Date());
  }

  /**
   * Who thinks for the voice (Settings, Voice; owner 2026-12-02): "local" with its Ollama model, else nothing (the
   * warm Claude Code session, or the free models; "free" skips Claude Code).
   */
  #thinker(): { via?: "local"; model?: string } {
    const s = this.status?.settings;
    return s?.thinker === "local" && s.thinker_model ? { via: "local", model: s.thinker_model } : {};
  }

  /** Who can think for the voice on This PC, and the one Jagnar suggests (from its graphics card). */
  thinkers(): Promise<VoiceThinkers> {
    return callThisPc<VoiceThinkers>("voice_thinkers", {}).then((t) => {
      this.have = {
        geminiKey: !!t.geminiKey,
        claude: t.claude,
        models: t.models.map((m) => m.name),
        cloudflareUrl: t.cloudflareUrl ?? "",
        searchKey: !!t.searchKey,
      };
      return t;
    });
  }

  /** What This PC has for talking (a Gemini key, Claude Code, Ollama's models), read with thinkers(). */
  have = $state<{
    geminiKey?: boolean;
    claude?: boolean;
    models?: string[];
    cloudflareUrl?: string;
    searchKey?: boolean;
  }>({});

  /** PLAN-VOICE-HANDS 9: talkers that failed lately, and the switches said already. */
  #fallbacks = new Fallbacks();

  /** The model on this computer that talks: the one chosen, else Nemotron 4B when it is in Ollama. */
  #localModel(): string {
    const s = this.status?.settings;
    if (s?.thinker === "local" && s.thinker_model) return s.thinker_model;
    return this.have.models?.includes(NEMOTRON_LOCAL) ? NEMOTRON_LOCAL : "";
  }

  /** PLAN-VOICE-HANDS 19-20: how strong a talker is (the built-in table, a knowledge release's rows, a saved check). */
  gradeFor(t: Talker): Graded & { id: string } {
    const s = this.status?.settings;
    const id = strengthIdOf(t, s, appSettings.value.brain.models[0]?.id ?? "", paidAgent()?.voiceRoles?.talker ?? "");
    if (!id) return { grade: "unknown", from: "none", id };
    return { ...gradeOf(id, strengthRelease.rows, s?.strength_checks), id };
  }

  /** The Claude model the voice talks with: the one picked, else the agent's talker role, else Claude Code's quick one. */
  #paidTalkModel(): string {
    return strengthIdOf("claude", this.status?.settings, "", paidAgent()?.voiceRoles?.talker ?? "");
  }

  /** PLAN-VOICE-HANDS 39: who reviews the paid talker's actions now ("" = the paid agent does not talk, or acts alone). */
  paidReviewer(): string {
    const s = this.status?.settings;
    if (talkerOf(s, this.have) !== "claude") return "";
    return paidReviewerOf(s, this.#paidTalkModel(), paidAgent()?.voiceRoles?.reviewer ?? "", this.#strong("claude"));
  }

  /** Whether a talker decides by itself when picked by hand (not yet graded counts as light: it gets a judge). */
  #strong = (t: Talker): boolean => this.gradeFor(t).grade === "strong";

  /** What judgeOf needs to know of This PC. */
  get #talkHave(): TalkHave {
    return { ...this.have, free: appSettings.value.brain.models.length > 0 };
  }

  /** Who checks the actions now (the judge), by how strong the talker is. */
  judgeNow(): Talker {
    return judgeOf(this.status?.settings, this.#talkHave, this.#strong);
  }

  /** Model ids whose short check runs now. */
  #checking = new Set<string>();
  /** The model id whose short check runs now ("" when none), for Settings. */
  checkingNow = $state("");

  /**
   * PLAN-VOICE-HANDS 20: the short check of a model the strength table does not know: CHECK_CASES go to it as voice
   * turns (never spoken), are scored in code and saved by model id. Null when it did not run or could not reach the
   * model at all (then it stays "not known yet" and keeps a judge).
   */
  async checkStrength(t: Talker, again = false): Promise<StrengthCheck | null> {
    const g = this.gradeFor(t);
    // A paid model is checked only when the user asks (Settings says it is paid, a few cents): never by itself.
    if (t === "claude" && !again) return null;
    if (!g.id || g.from === "table" || (g.from === "check" && !again) || this.#checking.has(g.id)) return null;
    this.#checking.add(g.id);
    this.checkingNow = g.id;
    try {
      const replies: (CheckReply | null)[] = [];
      for (const c of CHECK_CASES) {
        try {
          const a = await this.#thinkWith(t, VOICE_SYSTEM, checkPrompt(c.says, new Date()), "", false, "talk", true);
          replies.push(parseReply(a.raw) as unknown as CheckReply);
        } catch {
          replies.push(null);
        }
      }
      if (replies.every((r) => r === null)) return null;
      const result = scoreCheck(replies, new Date().toISOString().slice(0, 10));
      await this.set({ strength_checks: { ...(this.status?.settings.strength_checks ?? {}), [g.id]: result } });
      return result;
    } finally {
      this.#checking.delete(g.id);
      this.checkingNow = "";
    }
  }

  /** The model a talker uses, for the voice log ("" when it has no single model, as the free models in turn). */
  #modelOf(t: Talker, role: Role = "talk"): string {
    if (t === "cloudflare") return this.status?.settings.cf_model?.trim() || CLOUDFLARE_TALK;
    if (t === "gemini") return GEMINI_TALK;
    if (t === "local") return this.#localModel();
    if (t === "free") return this.lastFreeModel;
    if (t === "claude") return role === "review" ? this.paidReviewer() : this.#paidTalkModel();
    return "";
  }

  /** The call setup for Cloudflare Workers AI, or null when This PC has no Cloudflare token or account ID. */
  #cloudflareSetup() {
    const url = this.have.cloudflareUrl;
    return url ? cloudflareSetup(url, this.status?.settings.cf_model ?? "") : null;
  }

  /** Which free model answered last (core_decide says), for the voice log. */
  lastFreeModel = "";

  /** Which talkers can answer here (not known yet counts as yes: it is tried). */
  #can(role: Role): Record<Talker, boolean> {
    return {
      // Only with a known address: the account ID is in it.
      cloudflare: !!this.have.cloudflareUrl,
      gemini: !!this.have.geminiKey,
      free: appSettings.value.brain.models.length > 0,
      local: !!this.#localModel(),
      claude: this.have.claude !== false,
    };
  }

  /** One answer from one talker: Cloudflare and Gemini are left after TALK_TIMEOUT_MS without a word (STREAM_WHOLE_MS in all), the free models after TALK_TIMEOUT_MS. */
  async #thinkWith(
    t: Talker,
    system: string,
    prompt: string,
    id: string,
    thenListen: boolean,
    role: Role,
    quiet = false,
  ): Promise<{ raw: string; spoken: boolean; firstWordsMs?: number; totalMs?: number }> {
    const started = Date.now();
    if (t === "cloudflare" || t === "gemini") {
      const setup = t === "cloudflare" ? this.#cloudflareSetup() : this.have.geminiKey ? geminiSetup() : null;
      if (!setup) throw new Error("not set up here");
      // Spoken sentence by sentence while it is written (owner 2026-12-21), by This PC's core like the warm session;
      // only a reply that starts the answer is read early, so leaked thinking is never spoken.
      return withTimeout(
        callThisPc<{ raw: string; spoken: boolean; firstWordsMs: number; totalMs: number }>("voice_answer", {
          system,
          prompt,
          id,
          thenListen,
          quiet,
          // A talker's reply is read while written only once it is marked plain talk (the core checks it).
          talker: role === "talk",
          language: this.languageName(),
          via: "setup",
          setup: JSON.stringify(setup),
        }),
        STREAM_WHOLE_MS,
      );
    }
    if (t === "free") {
      const raw = await withTimeout(
        freeDecide(system, prompt).then((a) => {
          this.lastFreeModel = a.by;
          return a.text;
        }),
        TALK_TIMEOUT_MS,
      );
      const ms = Date.now() - started;
      return { raw, spoken: false, firstWordsMs: ms, totalMs: ms };
    }
    // PLAN-VOICE-HANDS 39: the reviewer is one question to the same agent with its own model (the warm session stays
    // with the talker's model); its decision is said after it is checked, never while written.
    if (t === "claude" && role === "review") {
      const raw = await callThisPc<string>("voice_think", { system, prompt, claudeModel: this.paidReviewer() });
      const ms = Date.now() - started;
      return { raw, spoken: false, firstWordsMs: ms, totalMs: ms };
    }
    return callThisPc<{ raw: string; spoken: boolean; firstWordsMs: number; totalMs: number }>("voice_answer", {
      system,
      prompt,
      id,
      thenListen,
      quiet,
      talker: role === "talk",
      language: this.languageName(),
      ...(t === "local" ? { via: "local", model: this.#localModel() } : { claudeModel: this.#paidTalkModel() }),
    });
  }

  /**
   * One answer from whoever talks (Settings, Voice, "Voice talks with"): Cloudflare or Gemini through the user's key,
   * the warm Claude Code session or the local model (spoken while written), or the free models. When it fails, the
   * next in the fallback order answers (Cloudflare, the free models, the model on this computer, Gemini, the paid agent);
   * the switch is said once, and a talker that failed is skipped for a few minutes.
   */
  async #think(
    system: string,
    prompt: string,
    id: string,
    thenListen: boolean,
    background = false,
    needReply = false,
    role: Role = "judge",
    project?: readonly Talker[],
  ): Promise<{ raw: string; spoken: boolean; firstWordsMs?: number; totalMs?: number }> {
    const chain = this.#chain(role, project);
    if (!chain.length) throw new Error("no model allowed to get project details can answer");
    // With project details, a chosen one not allowed is never asked: the first allowed takes its place (its switch
    // is said by #projectHandOver, not as a failure).
    const chosen = chain[0];
    const first = project ? this.#chain(role)[0] : chosen;
    if (project && first !== chosen && !background)
      this.#projectOnce(
        `to>${chosen}`,
        projectSay(chosen),
        `project details: ${TALKER_NAMES[first]} not allowed, ${TALKER_NAMES[chosen]} took the turn`,
      );
    const live = chain.filter((t) => !this.#fallbacks.skipped(t));
    const order = live.length ? live : chain;
    let why = "";
    let firstErr: unknown = null;
    // A plain-text reply kept in case no model writes a proper one (then it is better than nothing).
    let plain: { raw: string; spoken: boolean; firstWordsMs?: number; totalMs?: number } | null = null;
    // The chosen one skipped after failing a moment before: the log still says why.
    if (!order.includes(chosen))
      why = `skipped, failed a moment before: ${this.#fallbacks.why(chosen) || "no reason kept"}`;
    // Every try goes in the log: which model, how long it took, and the error (owner 2026-12-21).
    const tries: string[] = why ? [`${TALKER_NAMES[chosen]} ${why}`] : [];
    for (const t of order) {
      const started = Date.now();
      try {
        let a = await this.#thinkWith(t, system, prompt, id, thenListen, role);
        // A reply in another language than the user's speaking one is not spoken while written (the core holds it):
        // the same model is asked once more, told the language (Zorin 2026-12-31: Hindi in English letters).
        const wrong = needReply && !a.spoken ? wrongLanguage(a.raw, this.languageName()) : "";
        if (wrong)
          a = await this.#thinkWith(t, system, languageAgain(prompt, wrong, this.languageName()), id, thenListen, role);
        // A voice turn's reply with no answer in it, only the model's thinking (Nemotron 2026-12-22 spoke "The user
        // said 'It is not'. I'm not sure what they're referring to..."): never spoken, the next model answers.
        if (needReply && !a.spoken && !hasReply(a.raw)) {
          plain ??= a;
          throw new Error("only thinking, no answer in its reply");
        }
        this.#fallbacks.answered(t);
        this.answeredBy = t;
        this.lastBy = tryLine(
          t,
          this.#modelOf(t, role),
          Date.now() - started,
          undefined,
          a.spoken ? a.firstWordsMs : undefined,
        );
        this.lastFell = tries.join("; ");
        // A job in the background (learning after a talk) never speaks: the user is not talking to it (owner
        // 2026-12-21 heard "Cloudflare free is not answering" with no talk on).
        if (!background && t !== chosen && this.#fallbacks.sayOnce(chosen, t))
          void this.speak(fellBackSay(chosen, t, why || "too slow"), false).catch(() => {});
        return a;
      } catch (e) {
        const msg = e instanceof Error ? e.message : String(e);
        this.#fallbacks.failed(t, Date.now(), msg);
        tries.push(tryLine(t, this.#modelOf(t, role), Date.now() - started, msg));
        firstErr ??= e;
        if (t === chosen) why = msg;
      }
    }
    this.lastFell = tries.join("; ");
    if (plain) return plain;
    throw firstErr ?? new Error("nobody can answer");
  }

  /**
   * The models to try for a role, in order (talkChain). PLAN-VOICE-HANDS 25: a turn that carries project details
   * (`project` = the allowed models) only goes to allowed ones, the judge first when the chosen one is not allowed.
   */
  #chain(role: Role, project?: readonly Talker[]): Talker[] {
    // PLAN-VOICE-HANDS 39: a paid talker's action is reviewed by its own agent's reviewer only, never a free model.
    if (role === "review") return !project || project.includes("claude") ? ["claude"] : [];
    const s = this.status?.settings;
    const judge = judgeOf(s, this.#talkHave, this.#strong);
    const chain = talkChain(role === "talk" ? talkerOf(s, this.have) : judge, this.#can(role), role);
    return project ? projectOrder(chain, judge, project) : chain;
  }

  /** PLAN-VOICE-HANDS 25: switches and gaps for project details already said in this talk (each once). */
  #projectSaid = new Set<string>();
  /** A line for the next voice log entry about who got (or did not get) project details. */
  #projectNote = "";

  /** Says `line` once a talk (by `key`) and notes it for the voice log. */
  #projectOnce(key: string, line: string, note: string): void {
    if (!this.#projectNote.includes(note)) this.#projectNote = [this.#projectNote, note].filter(Boolean).join("; ");
    if (this.#projectSaid.has(key)) return;
    this.#projectSaid.add(key);
    void this.speak(line, false).catch(() => {});
  }

  /**
   * Asks Cloudflare Workers AI one short question the way a voice turn does (the same model and the same time limit),
   * for Settings, Voice, "Try Cloudflare": how long it took, or why it failed. Past the limit it keeps waiting (up to
   * two minutes), so a slow model shows its real time instead of only "too slow".
   */
  async tryCloudflare(): Promise<{ ok: boolean; text: string }> {
    await this.thinkers().catch(() => {});
    const started = Date.now();
    const secs = () => ((Date.now() - started) / 1000).toFixed(1);
    const model = this.#modelOf("cloudflare");
    const setup = this.#cloudflareSetup();
    if (!setup)
      return {
        ok: false,
        text: "Cloudflare is not set up on This PC: add the account ID and the token in Settings, Models, Cloudflare Workers AI.",
      };
    const call = callThisPc<[string, string]>("core_decide", {
      setup: JSON.stringify(setup),
      system: "You are a voice assistant. Answer in one short sentence.",
      prompt: "Say hello.",
    }).then(([, text]) => text);
    const said = (raw: string) => raw.trim().replace(/\s+/g, " ").slice(0, 80);
    try {
      const raw = await withTimeout(call, TALK_TIMEOUT_MS);
      return { ok: true, text: `${model} answered in ${secs()} s: "${said(raw)}"` };
    } catch (e) {
      const msg = e instanceof Error ? e.message : String(e);
      if (msg !== "too slow") return { ok: false, text: `${model} failed after ${secs()} s: ${msg.slice(0, 300)}` };
      const limit = TALK_TIMEOUT_MS / 1000;
      try {
        const raw = await withTimeout(call, 120_000 - TALK_TIMEOUT_MS);
        return {
          ok: false,
          text: `Too slow for the voice (${limit} s limit): ${model} answered after ${secs()} s: "${said(raw)}"`,
        };
      } catch (e2) {
        const m2 = e2 instanceof Error ? e2.message : String(e2);
        return { ok: false, text: `Too slow for the voice (${limit} s limit); after ${secs()} s: ${m2.slice(0, 300)}` };
      }
    }
  }

  /** How long the last answers took (S1): until the first words were spoken, and in all. */
  timing = $state<{ firstWordsMs: number; totalMs: number }[]>([]);

  /** PLAN-VOICE-HANDS 12: a picture from a prompt through This PC's Cloudflare account, saved in the project's pictures folder. */
  picture(prompt: string, dir: string): Promise<{ path: string; secs: number }> {
    return callThisPc<{ path: string; secs: number }>("voice_picture", { prompt, dir });
  }

  /** S6: a web search (Jagnar's own, or the user's service first); as facts for the model: the short answer a free
   * model wrote from the first pages (PLAN-SEARCH 5), else the results as lines. */
  async search(query: string, weather = "", news = false, question = ""): Promise<{ facts: string; count: number }> {
    const r = await callThisPc<{ text: string; count: number; answerSpoken?: string | null }>("voice_search", {
      query,
      weather,
      news,
      answer: "spoken",
      question,
    });
    return { facts: r.answerSpoken || r.text, count: r.count };
  }

  /** PLAN-SEARCH 6: the research the voice started, while it works (what it does now is shown and can be told). */
  researching = $state<{ id: string; question: string; note: string } | null>(null);

  /** Has a question researched on the web in the background and answers how it ended; the report is in `dir`. */
  async research(question: string, dir: string, every = 1500): Promise<ResearchState> {
    if (this.researching)
      throw new Error("I am still researching something else. Tell me to stop it, or wait until it is done.");
    // Held at once: a second ask in the same moment starts none.
    const mine = { id: "", question, note: "" };
    this.researching = mine;
    try {
      let r = await callThisPc<ResearchState>("web_research_start", { question, dir });
      while (r.state === "working") {
        this.researching = { id: r.id, question, note: r.note };
        await new Promise((done) => setTimeout(done, every));
        r = await callThisPc<ResearchState>("web_research_status", { id: r.id });
      }
      return r;
    } finally {
      this.researching = null;
    }
  }

  /** Stops the research under way; false when there is none. */
  async stopResearch(): Promise<boolean> {
    const id = this.researching?.id;
    if (!id) return false;
    await callThisPc("web_research_stop", { id });
    return true;
  }

  /** PLAN-SEARCH 4: how much of the web searches and pages read is kept on this computer. */
  webKept(): Promise<WebKept> {
    return callThisPc<WebKept>("web_store_info");
  }

  /** Forgets them all; answers what is left. */
  forgetWeb(): Promise<WebKept> {
    return callThisPc<WebKept>("web_store_clear");
  }

  async respond(
    text: string,
    place: string,
    chat = "",
    now = "",
    facts = "",
    recalled = "",
    foundNow = "",
    jagnar = "",
  ): Promise<VoiceReply & { spoken?: boolean }> {
    // A turn answered again with what a lookup found is the same turn: none of the first checks again.
    const again = !!(facts || recalled || foundNow || jagnar);
    // A yes/no question waits: its answer is judged first, on its own, by meaning in any language (Windows
    // 2026-12-21: "Shall I search in your browser?" then "Yes, go on" got chat talk from the full prompt twice).
    // Its own words heard back through the speakers or a headset (Windows 2026-12-21: "Sure! What would you like me
    // to do next?" went to Claude Code as the user's question): let go, nothing is said.
    const t0 = Date.now();
    if (!again && this.#spoken.some((x) => t0 - x.at < OWN_WORDS_MS && isOwnWords(text, x.text))) {
      const r: VoiceReply = { do: "ignore", own: true };
      this.logTurn(text, r.do, "own words heard back", "", "");
      return r;
    }
    const asked = this.pending;
    if (asked && asked.act !== "question" && !again) {
      const yes = await this.#yesOrNo(asked.question, text);
      // PLAN-SELF 5: a settings change or a command on another machine is done here, only on this clear yes.
      if (yes !== null && this.pending === asked && (asked.act === "setting_change" || asked.act === "machine_run"))
        return this.#changeAnswer(yes, text);
      if (yes !== null && this.pending === asked) {
        const r: VoiceReply = { do: "confirm", yes };
        this.logTurn(text, r.do, loggedSaid(r), this.lastBy, this.lastFell);
        this.lastBy = "";
        this.lastFell = "";
        return r;
      }
    }
    // PLAN-VOICE-HANDS 15: words nearly the same as the user's own a minute before are a sign of trouble (worked out
    // here, not by a model): the judge takes that turn.
    this.#repeated = false;
    if (!again) {
      const before = this.#heardLately.filter((h) => t0 - h.at < REPEAT_MS);
      this.#repeated = before.some((h) => nearlySame(text, h.text));
      this.#heardLately = [...before, { text, at: t0 }].slice(-6);
    }
    let r = await this.#respond(text, place, chat, now, facts, recalled, foundNow, false, jagnar);
    // "Go on" with nothing left unsaid (Mac 2026-12-05: a short answer offered to go on, "yes" got "I had finished"
    // twice): the user wants more on the subject, so the model is asked again for that; never a dead end.
    if (r.do === "go_on" && !this.unsaid.trim()) {
      // A question is waiting (Windows 2026-12-21: "Shall I search in your browser?", the user's "go on" got chat
      // talk twice and the search never opened): the model judges their words as the answer to it, by meaning.
      // More on its own last answer: the coding chat open on the screen is left out, and the last answer is named
      // (Windows 2026-12-26: after the news, "go on some more" got a Qlopy core table from the coding chat).
      const last = this.pending ? "" : ([...this.lines].reverse().find((l) => l.who === "jagnar")?.text ?? "");
      r = await this.#respond(
        `${text}
(${this.pending ? ANSWER_ASKED : TELL_MORE}${last ? ` Your last answer was: ${last}` : ""})`,
        place,
        this.pending ? chat : "",
        now,
        facts,
        recalled,
        foundNow,
        false,
        jagnar,
      );
      if (r.do === "go_on")
        r = { do: "answer", say: "That was all I had on it. Ask me about any part of it and I will tell you more." };
    }
    // PLAN-VOICE-HANDS 23: the answer to "which one did you mean" is learned and the first words answered with it.
    const ask = this.findAsk;
    if (r.do === "pick" && ask && this.pending?.act === "question" && this.pending.target === FIND_ASK) {
      const item = pickedItem(r.answer, ask.labels, ask.items);
      if (!item) {
        const retry = `Which one: ${findQuestion(ask.labels)}`;
        this.pending = { ...this.pending, question: retry };
        return this.#findSays(text, `answer unclear ("${r.answer}"), asked again: ${retry}`, retry);
      }
      this.pending = null;
      this.findAsk = null;
      const pair: FoundName = { heard: ask.key, kind: item.kind, id: item.id, name: item.name };
      void this.set({ found_names: withFoundName(this.status?.settings.found_names, pair) }).catch(() => {});
      this.#know(item, ask.key);
      this.logTurn(
        text,
        "find",
        `answered: ${foundLine(item)}; kept for "${ask.key}"`,
        this.lastBy,
        this.lastFell,
        this.lastJudge,
      );
      this.#clearLast();
      const studied = await this.#studied(item, ask.key, ask.words);
      return this.respond(ask.words, place, chat, now, "", "", foundLine(studied));
    }
    if (r.do === "find") return this.#find(text, r, place, chat, now, foundNow);
    // PLAN-SELF 5: a yes the yes/no judge did not hear clearly never changes anything.
    if (r.do === "confirm" && (this.pending?.act === "setting_change" || this.pending?.act === "machine_run"))
      return this.#changeAnswer(null, text);
    if ((SELF_DOS as readonly string[]).includes(r.do))
      return this.#selfTurn(text, r as SelfReply, place, chat, now, facts, recalled, foundNow, jagnar);
    // The talk is kept in the voice's log (this machine only); a look back is asked again with what was found.
    if (r.do === "recall" && !recalled) {
      const found = await this.recall(r.query);
      return this.respond(text, place, chat, now, facts, found || "Nothing was found in the log.");
    }
    if (r.do === "recall") return { do: "answer", say: "I could not find that in what I kept of our talks." };
    this.logTurn(text, r.do, loggedSaid(r), this.lastBy, this.lastFell, this.lastJudge);
    this.lastBy = "";
    this.lastFell = "";
    this.lastJudge = "";
    // After a talk: learning, then About me summarised again when it changed (never during a turn, PLAN-VOICE-HANDS 22).
    if (r.do === "end") {
      this.endFinds();
      // A goodbye also stops following the chat: its answers are no longer read, words no longer go to its box (owner
      // 2026-12-22). A talk that only falls quiet keeps following.
      this.chatFollow = null;
      void this.learn().then(() => this.summarise());
    }
    return r;
  }

  #clearLast(): void {
    this.lastBy = "";
    this.lastFell = "";
    this.lastJudge = "";
  }

  /** PLAN-SELF 5: the change asked about now, kept here until the user's yes or no (never done without it). */
  #selfHeld: { r: SelfChange; at: number; question: string; place: string; chat: string; now: string } | null = null;

  /** A turn about Jagnar itself: its own words to the user, logged and kept in the talk. */
  #selfSays(text: string, route: string, logged: string, say: string): VoiceReply {
    this.logTurn(text, route, logged, this.lastBy, this.lastFell, this.lastJudge);
    this.#clearLast();
    this.history = [...this.history, { user: text, said: say }].slice(-TALK_KEPT);
    return { do: "answer", say };
  }

  /**
   * PLAN-SELF 5 (owner 2026-12-27: the voice must know Jagnar's machines and settings): a lookup in This PC's core with
   * the chats' own tools (machines, files on a linked machine, a setting, the user guide), then the same turn answered
   * again with what was found. A change is asked first (#askChange).
   */
  async #selfTurn(
    text: string,
    r: SelfReply,
    place: string,
    chat: string,
    now: string,
    facts: string,
    recalled: string,
    foundNow: string,
    jagnar: string,
  ): Promise<VoiceReply & { spoken?: boolean }> {
    const route = SELF_ROUTES[r.do];
    if (r.do === "setting_change" || r.do === "machine_run") return this.#askChange(text, r, place, chat, now, jagnar);
    // One lookup a turn: a second one is answered from what the first found.
    if (jagnar)
      return this.#selfSays(
        text,
        route,
        `${selfLogged(r)}: not looked up twice in a turn`,
        "I could not find more on that just now.",
      );
    const look = selfLookup(r);
    if (!look) return { do: "answer", say: "I could not look that up." };
    // Another machine takes a moment: said, unless the talker said its line already when it passed the turn on.
    if (r.do === "machine_files" && !this.lastJudge.startsWith("decided"))
      void this.speak("Let me check.", false).catch(() => {});
    let found: string;
    try {
      const got = await callThisPc<{ text?: string } | null>(look.cmd, look.args);
      found = selfFacts(String(got?.text ?? "")) || "Nothing came back.";
    } catch (e) {
      found = `That did not work: ${e instanceof Error ? e.message : String(e)}`;
    }
    this.logTurn(
      text,
      route,
      `${selfLogged(r)}: ${found.replace(/\s+/g, " ").slice(0, 300)}`,
      this.lastBy,
      this.lastFell,
      this.lastJudge,
    );
    this.#clearLast();
    return this.respond(text, place, chat, now, facts, recalled, foundNow, found);
  }

  /**
   * PLAN-SELF 5: a settings change (checked in the core first, nothing saved) or a command on another machine: the
   * question is asked and kept with what it is about; only the user's clear spoken yes does it (#changeAnswer). A
   * change the core refuses is not asked: the talker gets the reason and the settings once to ask again rightly.
   */
  async #askChange(
    text: string,
    r: SelfChange,
    place: string,
    chat: string,
    now: string,
    jagnar: string,
  ): Promise<VoiceReply & { spoken?: boolean }> {
    const route = SELF_ROUTES[r.do];
    let plan = "";
    if (r.do === "setting_change") {
      try {
        const got = await callThisPc<{ text?: string } | null>("voice_settings_check", { key: r.key, value: r.value });
        plan = String(got?.text ?? "");
      } catch (e) {
        const why = e instanceof Error ? e.message : String(e);
        if (jagnar) return this.#selfSays(text, route, `${selfLogged(r)}: refused, ${why}`, why);
        this.logTurn(text, route, `${selfLogged(r)}: refused, ${why}`, this.lastBy, this.lastFell, this.lastJudge);
        this.#clearLast();
        const part = r.key.split(".")[0].toLowerCase() === "voice" ? "voice" : "app";
        const list = await callThisPc<{ text?: string } | null>("voice_settings_get", { key: part }).catch(() => null);
        return this.respond(
          text,
          place,
          chat,
          now,
          "",
          "",
          "",
          selfFacts(`That change was not made: ${why}\nThe settings now:\n${String(list?.text ?? "")}`),
        );
      }
    }
    const question = changeQuestion(r, plan);
    this.#selfHeld = { r, at: Date.now(), question, place, chat, now };
    this.pending = { act: r.do, target: r.do === "machine_run" ? r.machine : r.key, question };
    this.logTurn(
      text,
      route,
      `asked: ${question} (${plan || selfLogged(r)})`,
      this.lastBy,
      this.lastFell,
      this.lastJudge,
    );
    this.#clearLast();
    this.history = [...this.history, { user: text, said: question }].slice(-TALK_KEPT);
    return { ...r, say: question };
  }

  /**
   * PLAN-SELF 5: the user's answer to the change asked about (null: no clear yes or no). Done only on a clear yes
   * within SELF_YES_MS, in the user's own voice where the voice print can tell (voice hands step 5); the talker then
   * says what came of it. Anything else does nothing and says so.
   */
  async #changeAnswer(yes: boolean | null, text: string): Promise<VoiceReply & { spoken?: boolean }> {
    const held = this.#selfHeld;
    this.#selfHeld = null;
    const asked = this.pending;
    this.pending = null;
    if (!held || asked?.question !== held.question)
      return this.#selfSays(
        text,
        "setting change",
        "answer with nothing asked",
        "That question has gone, so I did nothing.",
      );
    const route = SELF_ROUTES[held.r.do];
    const what = selfLogged(held.r);
    const none = held.r.do === "machine_run" ? "I did not run it." : "I left it as it is.";
    if (yes === null)
      return this.#selfSays(text, route, `no clear yes: ${what} not done`, `I did not hear a clear yes, so ${none}`);
    if (!yes) return this.#selfSays(text, route, `no: ${what} not done`, `OK, ${none}`);
    if (Date.now() - held.at > SELF_YES_MS)
      return this.#selfSays(text, route, `yes came too late: ${what} not done`, `That question timed out, so ${none}`);
    if (this.heardMe === false)
      return this.#selfSays(
        text,
        route,
        `yes not in the user's own voice: ${what} not done`,
        `That yes did not sound like you, so ${none}`,
      );
    const r = held.r;
    if (r.do === "machine_run") void this.speak("Running it.", false).catch(() => {});
    let result: string;
    try {
      const got = await callThisPc<{ text?: string } | null>(
        r.do === "machine_run" ? "voice_machine_run" : "voice_settings_set",
        r.do === "machine_run" ? { machine: r.machine, command: r.command } : { key: r.key, value: r.value },
      );
      result = String(got?.text ?? "Done.");
    } catch (e) {
      const why = e instanceof Error ? e.message : String(e);
      return this.#selfSays(text, route, `yes: ${what} failed, ${why}`, `That did not work: ${why}`);
    }
    this.logTurn(text, route, `yes: ${what}: ${result.replace(/\s+/g, " ").slice(0, 300)}`);
    this.#clearLast();
    return this.respond(
      text,
      held.place,
      held.chat,
      held.now,
      "",
      "",
      "",
      selfFacts(`You asked "${held.question}", the user said yes, and it was done. What came of it:\n${result}`),
    );
  }

  /** A found item is kept for the rest of the talk (the newest replaces an older one of the same item). */
  #know(item: FoundItem, key: string): void {
    this.known = [{ ...item, key }, ...this.known.filter((k) => !(k.kind === item.kind && k.id === item.id))].slice(
      0,
      10,
    );
  }

  /** A lookup's own words to the user (a question or "not known"): logged, kept in the talk, and said. */
  #findSays(text: string, logged: string, say: string): VoiceReply {
    this.logTurn(text, "find", logged, this.lastBy, this.lastFell, this.lastJudge);
    this.#clearLast();
    const last = this.history.at(-1);
    if (last?.user === text) last.said = say;
    else this.history = [...this.history, { user: text, said: say }].slice(-TALK_KEPT);
    return { do: "answer", say };
  }

  /**
   * PLAN-VOICE-HANDS 23 (owner 2026-12-22): a project, plan, task, reminder or note named by the user, looked up in
   * Jagnar's own lists on This PC by how it sounds (no model). One match: the same turn is answered again with it.
   * Names that sound alike: asked which one, never guessed. None: it says it does not know that one yet.
   */
  async #find(
    text: string,
    r: Extract<VoiceReply, { do: "find" }>,
    place: string,
    chat: string,
    now: string,
    foundNow: string,
  ): Promise<VoiceReply & { spoken?: boolean }> {
    // One lookup a turn: a second one is answered from what the first found.
    if (foundNow)
      return this.#findSays(
        text,
        `again for "${r.name}": not looked up twice in a turn`,
        "I could not find more on that just now.",
      );
    const key = findKey(r.name);
    // Found earlier in this talk: not looked up again.
    const kept = this.known.find((k) => k.key === key || findKey(k.name) === key);
    if (kept) {
      this.logTurn(
        text,
        "find",
        `heard "${r.name}": known in this talk, ${foundLine(kept)}`,
        this.lastBy,
        this.lastFell,
        this.lastJudge,
      );
      this.#clearLast();
      // A project known by name only (opened, or its study not done yet) is studied before the turn is answered.
      const known = kept.kind === "project" && !kept.summary ? await this.#studied(kept, kept.key ?? key, text) : kept;
      return this.respond(text, place, chat, now, "", "", foundLine(known));
    }
    // The talker already said its line when it passed the turn on.
    if (!this.lastJudge.startsWith("decided")) void this.speak(r.say || "Give me a moment.", false).catch(() => {});
    const found = findResultOf(
      await callThisPc<unknown>("voice_find", { name: r.name, kind: r.kind }).catch(() => null),
      r.name,
    );
    // A learned item that is gone: its pair is forgotten (the name was matched afresh).
    if (found.gone) {
      const list = this.status?.settings.found_names ?? [];
      const left = list.filter((p) => findKey(p.heard) !== found.key);
      if (left.length !== list.length) void this.set({ found_names: left }).catch(() => {});
    }
    const heard = `heard "${r.name}"${r.kind ? ` (${r.kind})` : ""}`;
    if (found.result === "found") {
      const item = found.items[0];
      this.#know(item, found.key);
      this.logTurn(
        text,
        "find",
        `${heard}: found ${foundLine(item)}${found.learned ? " (answered before)" : ""}`,
        this.lastBy,
        this.lastFell,
        this.lastJudge,
      );
      this.#clearLast();
      // A found project is studied (its index, notes, decisions and plans) before the turn is answered again
      // (PLAN-VOICE-HANDS 24); step 26 acts on the found item by its kind and id.
      const studied = await this.#studied(item, found.key, text);
      return this.respond(text, place, chat, now, "", "", foundLine(studied));
    }
    if (found.result === "ask") {
      const labels = choiceLabels(found.items);
      const question = findQuestion(labels);
      this.findAsk = { key: found.key, words: text, items: found.items, labels };
      this.pending = { act: "question", target: FIND_ASK, question, options: labels };
      return this.#findSays(text, `${heard}: asked ${question}`, question);
    }
    return this.#findSays(text, `${heard}: nothing found`, `I do not know ${r.name} yet.`);
  }

  /**
   * PLAN-VOICE-HANDS 24 (owner 2026-12-22): a found project studied before the turn is answered again. This PC's core
   * compares the kept summary's stamps in code: unchanged = the kept summary at once, no model; changed or new = a
   * quiet model (the study chain) writes or updates the summary from only what changed, kept with fresh stamps. A slow
   * study (an index to build, or past STUDY_SLOW_MS) says it takes a few more moments. The item comes back with the
   * summary as its detail and stays known for the talk, so words the user went on with are answered with it too.
   * Anything else found, or a study that fails, comes back as it was.
   */
  async #studied(item: FoundItem, key: string, words: string, quiet = false): Promise<FoundItem> {
    if (item.kind !== "project") return item;
    const started = Date.now();
    // quiet: a study started by itself (a project the voice opened) says nothing while it works.
    let said = quiet;
    const moments = () => {
      if (said) return;
      said = true;
      void this.speak(STUDY_MOMENTS, false).catch(() => {});
    };
    const timer = setTimeout(moments, STUDY_SLOW_MS);
    try {
      const st = studyOf(await callThisPc<unknown>("voice_study", { id: item.id }).catch(() => null));
      if (!st) return item;
      let summary = st.summary;
      let made = false;
      let tries: string[] = [];
      let by = "";
      // PLAN-VOICE-HANDS 25: a study only goes to the models allowed project details; none set up = no study.
      const chain = studyChain(this.#can("judge"), projectModelsOf(this.status?.settings));
      if (st.state !== "same" && !chain.length) {
        this.#projectOnce("study", STUDY_NONE_SAY, "");
        this.logTurn(words, "study", `${item.name}: not studied: no model allowed to get project details is set up`);
        return item;
      }
      if (st.state !== "same") {
        if (st.built) moments();
        const done = await this.#quietSummary(
          chain,
          STUDY_SYSTEM,
          st.state === "new" ? studyPrompt(st) : restudyPrompt(st),
          `study-${started}`,
          STUDY_MAX,
        );
        tries = done.tries;
        if (done.text) {
          const kept = await callThisPc<{ summary?: string } | null>("voice_study_save", {
            id: item.id,
            summary: done.text,
            sources: st.sources,
          }).catch(() => null);
          summary = (typeof kept?.summary === "string" && kept.summary) || done.text;
          made = true;
          by = done.by;
        }
      }
      this.logTurn(words, "study", `${item.name}: ${studyLogLine(st, made)}`, by, tries.join("; "));
      const studied = { ...item, detail: studiedDetail(item.detail, summary), folder: item.detail, summary };
      this.#know(studied, key);
      return studied;
    } finally {
      clearTimeout(timer);
    }
  }

  /**
   * A quiet summary (never spoken) from the first model of `chain` that writes one, those that failed lately last.
   * Its text ("" when every model failed), who wrote it and the failed tries, for the log.
   */
  async #quietSummary(
    chain: Talker[],
    system: string,
    prompt: string,
    id: string,
    max: number,
  ): Promise<{ text: string; by: string; tries: string[] }> {
    const order = [
      ...chain.filter((t) => !this.#fallbacks.skipped(t)),
      ...chain.filter((t) => this.#fallbacks.skipped(t)),
    ];
    const tries: string[] = [];
    for (const t of order) {
      const started = Date.now();
      try {
        const a = await this.#thinkWith(t, system, prompt, id, false, "judge", true);
        const text = summaryOf(a.raw, max);
        if (!text) throw new Error("no summary in its reply");
        return { text, by: tryLine(t, this.#modelOf(t, "judge"), Date.now() - started), tries };
      } catch (e) {
        tries.push(
          tryLine(t, this.#modelOf(t, "judge"), Date.now() - started, e instanceof Error ? e.message : String(e)),
        );
      }
    }
    return { text: "", by: "", tries };
  }

  /** Whether the user's words answer the question asked with yes (true) or no (false); null = something else. */
  async #yesOrNo(question: string, words: string): Promise<boolean | null> {
    try {
      const a = await this.#think(YES_NO_SYSTEM, yesNoPrompt(question, words), `yn-${Date.now()}`, false, true);
      return yesNoOf(a.raw);
    } catch {
      return null;
    }
  }

  async #respond(
    text: string,
    place: string,
    chat: string,
    now: string,
    facts: string,
    recalled: string,
    foundNow = "",
    bare = false,
    jagnar = "",
  ): Promise<VoiceReply & { spoken?: boolean }> {
    // The talk this answers: the helper does not speak it if the user went on talking meanwhile.
    const turn = this.turn;
    // PLAN-VOICE-HANDS 25 (owner 2026-12-22), enforced here and not asked of the model: a turn whose prompt carries
    // project details (a found project's folder or studied summary) only goes to the models the user allows them to.
    // A talker not allowed hands the whole turn to the judge (or the next allowed model), said once a talk; with no
    // allowed model able to answer, the turn is answered without the details (`bare`), and that is said once too.
    const st = this.status?.settings;
    // PLAN-VOICE-HANDS 39: a light paid talker with a reviewer splits too: its actions go to the reviewer.
    const reviewer = this.paidReviewer();
    let split = !!reviewer || talkerOf(st, this.have) !== judgeOf(st, this.#talkHave, this.#strong);
    let known: FoundItem[] = this.known;
    let project: Talker[] | undefined;
    if (!bare && carriesProject(known, foundNow)) {
      const allowed = projectModelsOf(st);
      const lead: Role = split ? "talk" : "judge";
      const first = this.#chain(lead)[0];
      const order = this.#chain(lead, allowed);
      if (!order.length) bare = true;
      else {
        project = allowed;
        if (!allowed.includes(first)) {
          // The judge (or whoever is first allowed) takes the whole turn, talking and deciding: a talker reply to
          // check would only send it to the same model again.
          // A judge not allowed either is passed over in #think, which says so itself.
          split = false;
          const judge = this.#chain("judge")[0];
          if (allowed.includes(judge))
            this.#projectOnce(
              `to>${judge}`,
              projectSay(judge),
              `project details: ${TALKER_NAMES[first]} not allowed, ${TALKER_NAMES[judge]} took the turn`,
            );
        }
      }
    }
    if (bare && carriesProject(known, foundNow)) {
      ({ known, foundNow } = withoutProjectDetail(known, foundNow));
      this.#projectOnce("none", PROJECT_NONE_SAY, "project details left out: no allowed model can answer");
    }
    const past = talkSoFar(this.history);
    // Answers come in the language the user picked for speaking (Settings, Voice), not in whatever script the
    // listener wrote: with the language found by itself it wrote English as Chinese or Arabic and the answers
    // followed (owner, 2026-12-01).
    const code = this.status?.settings.speak_lang || "en";
    const language = SPEAK_LANGS.find(([c]) => c === code)?.[1] ?? "English";
    const stay = this.status?.settings.stay
      ? `Keep listening is on: you hear everything said near the computer, without "Hey Jagnar". If these words are not meant for you (talk with someone else, a call, reading aloud, the TV, a half word or noise), reply {"do":"ignore"}.\n`
      : "";
    const [windows, aboutMe, skills, self] = await Promise.all([
      this.openWindows(),
      this.aboutMe(),
      this.skillsForVoice(),
      this.selfBrief(),
    ]);
    // M1: how it talks, the user's name, and (at the start of a talk) how long since the last one.
    const manner = personalityLines(
      this.status?.settings.personality,
      this.status?.settings.user_name ?? "",
      this.history.length === 0 ? sinceLastTalk() : null,
    );
    const mood = this.status?.settings.hear_mood === false ? "" : moodLine(this.heardMood);
    // PLAN-VOICE-HANDS 9: hard questions may go quietly to the paid model (on in Settings, Voice; not when it talks).
    const asking = project && !project.includes("claude") ? null : this.#canAskPaid();
    const strong = asking ? `\nA stronger model can be asked: ${asking.name}.` : "";
    const prompt = `${manner}${mood}${stay}${past ? `The talk so far:\n${past}\n\n` : ""}The user is working in: ${place || "no project"}.${chat ? `\nThe chat open on the screen, newest last (what the user and the coding agent said; bring it up only when the user asks about it or about that work):\n${chat}\n` : ""}\nThe user's language: ${language} (every "say" in ${language}).\n${clockLine(new Date())}${this.unsaid ? `\nYou were saying this out loud when the user cut in; not said yet: ${this.unsaid}` : ""}\n
What you can open in the app (id: what it opens):
${actionsForVoice()}${now ? `\nRunning now: ${now}` : ""}${this.found.length ? `\nFiles found just now (newest first):\n${this.found.map((f, i) => `${i + 1}. ${f}`).join("\n")}` : ""}${this.pending ? (this.pending.act === "question" ? `\nYou asked the user a question with choices (${(this.pending.options ?? []).join("; ") || "their own words"}): ${this.pending.question}` : `\nYou asked the user (yes/no): ${this.pending.question}`) : ""}${this.doing ? `\nWorking on the screen now (a job): ${this.doing.goal}` : ""}${this.researching ? `\nA web research is under way: ${this.researching.question} (${this.researching.note || "starting"})` : ""}${windows ? `\nOpen windows on this computer now, front first (title, program):\n${windows}` : ""}${facts ? "" : searchLine(this.status?.settings.search)}${this.have.cloudflareUrl ? "\nPictures: set up (free through Cloudflare, saved in the project's pictures folder)." : ""}${facts ? `\nFresh facts from a web search for this question (answer from them; do not search again):\n${facts}` : ""}${aboutMe}${selfBriefForVoice(self)}${misheardForVoice(this.status?.settings)}${this.placesLine()}${notesForVoice(this.status?.settings.notes)}${skills ? `\nSkills the user taught you (name: first step):\n${skills}` : ""}${followLine(this.chatFollow, this.box)}${this.lesson ? "\nA lesson is on now: the user is showing you how they do a job, and you are watching." : ""}${recalled ? `\nEarlier talks from the voice's log (oldest first; answer from them, do not look back again):\n${recalled}` : ""}${knownForVoice(known, foundNow)}${this.addedLine()}${foundNow ? `\nFound just now in Jagnar's lists for these words (answer from it; do not find it again): ${foundNow}` : ""}${selfFactsLine(jagnar)}${strong}
The user says now: ${text}${
      recalled
        ? `
(You looked back already: answer now from the earlier talks above.)`
        : ""
    }`;
    // S5: decided here when sure, with no model call.
    const here = facts || recalled || foundNow || jagnar || this.lesson ? null : await this.decideHere(text);
    if (here) {
      this.lastBy = "this computer (no model)";
      const hereSaid = turnSaid(here);
      if (hereSaid) this.history = [...this.history, { user: text, said: hereSaid }].slice(-TALK_KEPT);
      if (here.do === "end") this.unsaid = "";
      return here;
    }
    let raw = "";
    let spoken = false;
    // PLAN-VOICE-HANDS 14: the talker (free and quick) leads the turn and answers plain talk; every action goes to the
    // judge. One model in both roles (no free talker here, or the same picked twice) answers the turn as before
    // (`split` is worked out above, with project details in mind).
    // PLAN-VOICE-HANDS 20: a talker picked by hand that is not graded yet gets its short check (it has a judge until then).
    if (st?.thinker) {
      const tk = talkerOf(st, this.have);
      if (this.gradeFor(tk).grade === "unknown") void this.checkStrength(tk).catch(() => {});
    }
    // PLAN-VOICE-HANDS 15: the user said nearly the same a moment ago: the judge answers this turn, the talker is not asked.
    const repeated = this.#repeated;
    this.#repeated = false;
    // PLAN-VOICE-HANDS 27: the user's own projects, tasks and reminders named word for word, matched in This PC's core
    // while the talker thinks (no model tokens); one not looked up has the judge step in below.
    const named: Promise<unknown> =
      split && !repeated ? callThisPc<unknown>("voice_named", { heard: text }).catch(() => []) : Promise.resolve([]);
    try {
      // PLAN-VOICE-HANDS 34 (owner 2026-12-22): while the voice follows a chat it started, a light talker never keeps
      // the turn: the judge decides it (a talker once said "Got it, asking the chat now" with nothing sent).
      const followed = split && !repeated && !!this.chatFollow;
      if (split && (repeated || followed)) {
        const why = repeated ? "the user said nearly the same a moment ago" : "a chat the voice runs is followed";
        const j = await this.#judgeTurn(prompt, turn, stepInNote(why, ""), "", project);
        raw = j.raw;
        spoken = j.spoken;
        this.lastJudge = `stepped in: ${why}`;
      } else {
        // S2/S3 + PLAN-VOICE-HANDS 7: whoever talks (Settings, Voice); the warm session and the local model speak
        // while they write. A reply that only repeats the user's words is asked for once more (Nemotron once said
        // "Oh my goodness. What day is today?" back instead of the day).
        for (let tries = 0; tries < 2; tries++) {
          const a = await this.#think(
            split ? VOICE_SYSTEM + TALKER_RULE : VOICE_SYSTEM,
            prompt,
            `t${turn}-${Date.now()}`,
            true,
            false,
            true,
            split ? "talk" : "judge",
            project,
          );
          raw = a.raw;
          spoken = a.spoken;
          if (a.totalMs !== undefined)
            this.timing = [...this.timing.slice(-9), { firstWordsMs: a.firstWordsMs ?? a.totalMs, totalMs: a.totalMs }];
          const first = parseReply(raw);
          if (spoken || first.do !== "answer" || !isEcho(text, first.say)) break;
          if (tries === 1)
            raw = JSON.stringify({ meant: "talk", do: "answer", say: "Sorry, I lost that. Say it once more?" });
        }
        // Enforced here, not trusted to the model: a talker reply that is not plain talk is never run; the same turn goes
        // to the judge with the whole case, and the judge's reply is run and spoken as it is.
        if (split && !talkerKeeps(raw, toScreenWhenNeeded(parseReply(raw), raw, text, this.lastWindows))) {
          const line = passLine(raw);
          // A talker that spoke while it wrote has said its line already ("Let me check"): nothing more before the judge.
          if (!spoken) void this.speak(line, false, `t${turn}-p${Date.now()}`).catch(() => {});
          const talkerRaw = raw;
          const j = await this.#judgeTurn(prompt, turn, judgeNote(line), "passed it on", project);
          raw = j.raw;
          spoken = j.spoken;
          this.lastJudge = reviewer ? `decided, review ${reviewDecision(talkerRaw, raw)}` : "decided";
        } else if (split) {
          // PLAN-VOICE-HANDS 15: the talker kept the turn but its reply shows trouble (the user corrects it or repeats,
          // it is not sure, or plain talk says something was done): the judge answers instead, its answer replaces the
          // talker's (a new answer cuts in on one being spoken).
          const why = troubleOf(raw) || unlookedOf(await named, known, foundNow);
          if (why) {
            const said = spoken ? turnSaid(parseReply(raw)) : "";
            const j = await this.#judgeTurn(prompt, turn, stepInNote(why, said), "kept it", project);
            raw = j.raw;
            spoken = j.spoken;
            this.lastJudge = `stepped in: ${why}`;
          }
        }
      }
    } catch (e) {
      // Every allowed model failed this turn: answered once more without the project details.
      if (project) return this.#respond(text, place, chat, now, facts, recalled, foundNow, true, jagnar);
      return { do: "fail", say: `I could not think about that: ${e instanceof Error ? e.message : String(e)}` };
    }
    // The routing guard: a request in a named app, on something already open, or an empty app action goes to the
    // screen, whatever the quick model picked (owner 2026-12-04: a second PageSpeed tab in Vivaldi).
    const r: VoiceReply & { spoken?: boolean } = {
      ...toScreenWhenNeeded(parseReply(raw), raw, text, this.lastWindows),
      spoken,
    };
    if (r.do === "ask") {
      // The paid model may not get project details (Settings, Voice): it is not asked with them.
      if (project && !project.includes("claude"))
        return {
          do: "answer",
          say: "I may not send project details to the paid model, so I cannot ask it about this.",
        };
      return this.#askPaid(text, r.question, prompt, turn);
    }
    if (spoken && r.do === "answer") {
      this.said = r.say;
      this.lines = withLine(this.lines, "jagnar", r.say);
    }
    // Every turn goes into the talk, what it did as well as what it said (owner 2026-12-22: it opened Dhaka Post and
    // a moment later said it had opened no page).
    const said = turnSaid(r);
    if (said) this.history = [...this.history, { user: text, said }].slice(-TALK_KEPT);
    if (r.do === "end") this.unsaid = "";
    return r;
  }

  /**
   * One turn decided by the judge (PLAN-VOICE-HANDS 14-15): the whole case (the talker's prompt) with a note on why it
   * is the judge's; the voice log keeps who decided after what the talker did, and every failed try of both.
   */
  async #judgeTurn(
    prompt: string,
    turn: number,
    note: string,
    talkerDid = "",
    project?: readonly Talker[],
  ): Promise<{ raw: string; spoken: boolean; firstWordsMs?: number; totalMs?: number }> {
    const [talkBy, talkFell] = [this.lastBy, this.lastFell];
    const j = await this.#think(
      VOICE_SYSTEM,
      `${prompt}\n${note}\n${TEACH}`,
      `t${turn}-${Date.now()}`,
      true,
      false,
      true,
      this.paidReviewer() ? "review" : "judge",
      project,
    );
    // PLAN-VOICE-HANDS 16: what the judge wrote down for next time is kept (a failure to keep it is never in the way).
    const learned = noteOf(j.raw);
    if (learned) void this.set({ notes: withNote(this.status?.settings.notes, learned, Date.now()) }).catch(() => {});
    this.lastBy = talkerDid && talkBy ? `${this.lastBy} decided (${talkBy} ${talkerDid})` : `${this.lastBy} decided`;
    this.lastFell = [talkerDid ? talkFell : "", this.lastFell].filter(Boolean).join("; ");
    return j;
  }

  /** PLAN-VOICE-HANDS 15: the user's words of the last minute, and whether the words now nearly repeat them. */
  #heardLately: { text: string; at: number }[] = [];
  #repeated = false;
  /** Why the judge took the last turn ("decided", "stepped in: <why>"), "" when the talker answered it. */
  lastJudge = "";

  /** The paid model that hard questions may go to now, or null (off, it talks itself, none, or at its limit). */
  #canAskPaid(): { name: string } | null {
    const s = this.status?.settings;
    if (!workSettings(s, this.have.claude !== false).askPaid) return null;
    if (judgeOf(s, this.#talkHave, this.#strong) === "claude") return null;
    const have = this.workHave();
    return have.paid && !have.paidLimited ? { name: have.paid.name } : null;
  }

  /**
   * PLAN-VOICE-HANDS 9: a question the talker cannot answer goes to the paid model as one small request (the warm
   * session, its answer spoken while written); an "asked" line goes into the voice log.
   */
  async #askPaid(
    text: string,
    question: string,
    prompt: string,
    turn: number,
  ): Promise<VoiceReply & { spoken?: boolean }> {
    const name = this.#canAskPaid()?.name ?? "the paid model";
    this.logTurn(question, "ask", `asked ${name}`);
    try {
      const a = await callThisPc<{ raw: string; spoken: boolean }>("voice_answer", {
        system: VOICE_SYSTEM,
        prompt: `${prompt}\n(The quick model passed this question to you, the stronger model: answer it yourself in "answer"; never reply with "ask". The question: ${question})`,
        id: `ask${turn}-${Date.now()}`,
        thenListen: true,
        language: this.languageName(),
      });
      const r = parseReply(a.raw);
      if (r.do !== "answer") return { do: "fail", say: `I could not get an answer from ${name}.` };
      if (a.spoken) {
        this.said = r.say;
        this.lines = withLine(this.lines, "jagnar", r.say);
      }
      this.history = [...this.history, { user: text, said: r.say }].slice(-TALK_KEPT);
      this.lastBy = name;
      return { ...r, spoken: a.spoken };
    } catch (e) {
      return { do: "fail", say: `I could not ask ${name}: ${e instanceof Error ? e.message : String(e)}` };
    }
  }

  /** Keeps a turn in the voice's log on This PC (nothing when the log is off; a failure is never in the way). */
  logTurn(heard: string, route: string, said: string, by = "", fell = "", judge = ""): void {
    // PLAN-VOICE-HANDS 25: who got (or did not get) project details in this turn goes with the failed tries.
    if (this.#projectNote) {
      fell = [fell, this.#projectNote].filter(Boolean).join("; ");
      this.#projectNote = "";
    }
    const st = this.status?.settings;
    const listener = st?.online || st?.listener || "";
    // PLAN-VOICE-HANDS 21: how strong a talker picked by hand is, and where that came from.
    const g = st?.thinker ? this.gradeFor(talkerOf(st, this.have)) : null;
    const grade = g
      ? `${g.grade}${g.from === "none" ? "" : ` (${g.from}${g.score === undefined ? "" : ` ${g.score}`})`}`
      : "";
    void callThisPc("voice_log_add", {
      turn: {
        heard,
        listener,
        route,
        said,
        ...(by ? { by } : {}),
        ...(fell ? { fell } : {}),
        ...(judge ? { judge } : {}),
        ...(grade ? { grade } : {}),
      },
    }).catch(() => {});
  }

  /** Which model answered the last turn (for the voice log). */
  lastBy = "";
  /** The talker that answered the last turn (null before any): the big face's tag shows it. */
  answeredBy = $state<Talker | null>(null);

  /** Who talks now, shortly, for the tag on the big face: the one that answered last, else the one chosen. */
  get talkerNow(): string {
    return TALKER_SHORT[this.answeredBy ?? talkerOf(this.status?.settings, this.have)];
  }
  /** Why the chosen model did not answer the last turn (for the voice log), "" when it did. */
  lastFell = "";

  /** A model key was saved: a talker that failed is tried again at once (a new key is used on the next turn). */
  keySaved(): void {
    this.#fallbacks.retryAll();
    // A new Gemini or Cloudflare key (or Cloudflare account ID) is used from the next turn on.
    void this.thinkers().catch(() => {});
  }

  /** Removes the whole voice log on This PC. */
  clearLog(): Promise<void> {
    return callThisPc<void>("voice_log_clear", {});
  }

  /** Earlier talks matching `query` (the latest ones for ""), as lines for the model. */
  async recall(query: string): Promise<string> {
    try {
      const turns = await callThisPc<LoggedTurn[]>("voice_log_find", { query, limit: 20 });
      return recallLines(turns);
    } catch {
      return "";
    }
  }

  #thin: { at: number; value: VoiceThin | null } = { at: 0, value: null };

  /**
   * The thin layer (PLAN-VOICE-HANDS 22, owner 2026-12-22): About me summarised (the raw lines, trimmed, until a
   * summary is made) and the user's regular things, from This PC's core, fetched at most once a minute unless `fresh`.
   */
  async thin(fresh = false): Promise<VoiceThin | null> {
    if (!fresh && this.#thin.at && Date.now() - this.#thin.at < 60_000) return this.#thin.value;
    try {
      this.#thin = { at: Date.now(), value: (await callThisPc<VoiceThin | null>("voice_thin", {})) ?? null };
    } catch {
      this.#thin = { at: Date.now(), value: null };
    }
    return this.#thin.value;
  }

  /** What every turn carries about the user: the thin layer as prompt lines (never the whole memory). */
  async aboutMe(): Promise<string> {
    return thinForVoice(await this.thin());
  }

  /** A summary of About me is being made now. */
  summarising = $state(false);

  /**
   * Makes the About me summary when About me changed since the last one (or none was made yet), in the background:
   * after a talk, or when the thin layer is shown. Free and local models first, the paid agent last; quiet (never
   * spoken). Nothing is kept when every model failed: the raw lines go on being used and it is tried again next time.
   * True when a new summary was kept.
   */
  async summarise(): Promise<boolean> {
    if (this.summarising) return false;
    this.summarising = true;
    try {
      const now = await this.thin(true);
      if (!now?.stale) return false;
      const about = await callThisPc<{ fp: string; lines: string[] } | null>("voice_about_me", {});
      if (!about?.lines.length) return false;
      const can = this.#can("judge");
      const chain = summaryChain(can);
      const order = [
        ...chain.filter((t) => !this.#fallbacks.skipped(t)),
        ...chain.filter((t) => this.#fallbacks.skipped(t)),
      ];
      const tries: string[] = [];
      for (const t of order) {
        const started = Date.now();
        try {
          const a = await this.#thinkWith(
            t,
            SUMMARY_SYSTEM,
            summaryPrompt(about.lines),
            `summary-${started}`,
            false,
            "judge",
            true,
          );
          const summary = summaryOf(a.raw);
          if (!summary) throw new Error("no summary in its reply");
          await callThisPc("voice_about_me_summary", { summary, fp: about.fp });
          if (tries.length)
            this.logTurn(
              "",
              "summary",
              "About me summarised",
              tryLine(t, this.#modelOf(t, "judge"), Date.now() - started),
              tries.join("; "),
            );
          await this.thin(true);
          return true;
        } catch (e) {
          tries.push(
            tryLine(t, this.#modelOf(t, "judge"), Date.now() - started, e instanceof Error ? e.message : String(e)),
          );
        }
      }
      // A failure goes in the log too, so it can be looked up.
      if (tries.length) this.logTurn("", "summary", "About me not summarised", "", tries.join("; "));
      return false;
    } catch {
      return false;
    } finally {
      this.summarising = false;
    }
  }

  #learning = false;
  /** The last screen job whose end went into the log (its end may be told more than once). */
  #jobLogged = "";

  /**
   * After a talk: when the log has enough new turns, the model that thinks for the voice notes lasting things about
   * the user; they arrive in About me as suggestions the user keeps or deletes in Memory (owner 2026-12-04).
   */
  async learn(): Promise<void> {
    if (this.#learning) return;
    this.#learning = true;
    try {
      const input = await callThisPc<{
        lines: string;
        last: number;
        known: string[];
        misheard?: boolean;
        knownMisheard?: Misheard[];
      } | null>("voice_log_to_learn", {});
      if (!input) return;
      const system = learnSystem(!!input.misheard);
      const already = input.misheard
        ? `\n\nMisheard already (meant: as it was written):\n${misheardSummary(input.knownMisheard) || "(nothing)"}`
        : "";
      const prompt = `Already known:\n${input.known.map((k) => `- ${k}`).join("\n") || "(nothing)"}${already}\n\nThe log, oldest first:\n${input.lines}`;
      let raw: string;
      try {
        raw = (await this.#think(system, prompt, `learn-${Date.now()}`, false, true)).raw;
      } finally {
        // A model that failed on the way goes in the log too, so a failure the user heard about can be looked up.
        if (this.lastFell) this.logTurn("", "learn", "notes about the user after the talk", this.lastBy, this.lastFell);
      }
      await callThisPc("voice_log_learned", { raw, last: input.last });
    } catch {
      // Nothing learned this time; the same turns are read again after the next talk.
    } finally {
      this.#learning = false;
    }
  }

  tryVoice(): Promise<void> {
    return callThisPc<void>("voice_try", {});
  }
}

export const voice = new Voice();

const GREETINGS = new Set(["hey", "hi", "hay", "heh", "hai", "hei", "ok", "okay", "hello", "a", "eh"]);

/** The words after a greeting, joined and plain ("Hey, can you see" -> "canyousee"), as the voice helper keeps a
 * taught spelling (voice/src/engine.rs spelling_of); null without a greeting or with more than three words. */
export function spellingOf(text: string): string | null {
  const words = text
    .split(/\s+/)
    .map((w) => w.toLowerCase().replace(/[^\p{L}\p{N}]/gu, ""))
    .filter(Boolean);
  if (words.length < 2 || words.length > 4 || !GREETINGS.has(words[0])) return null;
  return words.slice(1).join("");
}

/** M3: how an answer is said (voice/src/mood.rs tone: speed and the pause after each sentence). */
export const TONES = ["warm", "cheerful", "calm", "serious", "gentle"] as const;
export type Tone = (typeof TONES)[number];

/** The tone the model gave, when it is one of TONES. */
export function toneOf(v: unknown): Tone | undefined {
  const t = typeof v === "string" ? v.trim().toLowerCase() : "";
  return (TONES as readonly string[]).includes(t) ? (t as Tone) : undefined;
}

export type VoiceReply =
  | { do: "answer"; say: string; tone?: Tone }
  | { do: "go_on" }
  | { do: "ignore"; own?: boolean }
  | { do: "read_on" }
  | { do: "read_off" }
  | { do: "read"; back: number }
  | { do: "chat"; message: string }
  | { do: "ask"; question: string }
  | { do: "work"; job: string; why: (typeof WORK_WHYS)[number]; say: string }
  | { do: "app"; action: string; say: string }
  | { do: "pc"; act: PcAct; target: string; say: string }
  | { do: "screen"; goal: string; say: string; skill?: string }
  | { do: "look"; goal: string; say: string }
  | { do: "lesson"; say: string }
  | { do: "note" }
  | { do: "lesson_end"; name: string; say: string }
  | { do: "lesson_cancel"; say: string }
  | { do: "confirm"; yes: boolean; say?: string }
  | { do: "pick"; answer: string }
  | { do: "search"; query: string; weather?: string; news?: boolean }
  | { do: "picture"; prompt: string }
  | { do: "research"; question: string }
  | { do: "research_stop" }
  | { do: "recall"; query: string }
  | { do: "find"; name: string; kind: FindKind | ""; say: string }
  | { do: "end"; say: string; tone?: Tone }
  | { do: "fail"; say: string }
  | { do: "draft"; text: string }
  | { do: "draft_read" }
  | { do: "draft_send" }
  | { do: "voice_off" }
  | AddReply
  | SelfReply;

/** A2: what the voice can do on the computer. Only close_app changes something, and it is asked first. */
export const PC_ACTS = ["open_url", "open_path", "open_app", "find", "close_app"] as const;
export type PcAct = (typeof PC_ACTS)[number];

/**
 * Who the voice is (owner 2026-12-04: asked "who built you", the voice named the company behind its model). The model
 * that thinks for it is the user's choice and never speaks as itself.
 */
export const JAGNAR_IDENTITY = `Who you are: you are Jagnar, made by the Jagnar Team (jagnar.com). When asked who made you, who built you, who you are or what you are, say that first, in the user's language. Never start an answer by saying who you are or who made you unless asked. Only when asked deeper (which person, who is behind the Jagnar Team, who founded it), say HM Siddiki. Never name a company, model or AI product as your maker or as what you are built on or with, and never say you are any other assistant. If asked which model thinks for you, say the user picks it in Settings, Voice.`;

/** Said with a "go on" that has nothing left unsaid: the model gives more on the subject instead. */
const TELL_MORE =
  'Nothing of your last answer is left unsaid: they want more on the same subject. Reply {"do":"answer"} that carries on from where your last answer ended, with new things, not repeating it.';

/** The short judge for a waiting yes/no question: only the question and the user's words, so nothing else wins. */
export const YES_NO_SYSTEM = `You judge one reply. The assistant asked the user a yes/no question, and the user answered by voice (a speech listener wrote it down, so it may be misheard). Decide by meaning, in any language or wording, whether the reply agrees (yes), declines (no), or is something else (a new request, a different subject, unclear). Agreeing words that also ask to carry on or hurry up are still yes. Reply with one JSON object only: {"means":"yes"} or {"means":"no"} or {"means":"other"}.`;

export function yesNoPrompt(question: string, words: string): string {
  return `The question: ${question}\nThe user's reply: ${words}`;
}

/** The judge's verdict: true = yes, false = no, null = something else or an unreadable reply. */
export function yesNoOf(raw: string): boolean | null {
  const m = raw.match(/"means"\s*:\s*"(yes|no|other)"/i);
  if (!m) return null;
  const v = m[1].toLowerCase();
  return v === "yes" ? true : v === "no" ? false : null;
}

/** Said with a "go on" that has nothing left unsaid while a question waits: these words answer it. */
const ANSWER_ASKED =
  'Nothing of your last answer is left unsaid, and you asked the user a question (below): these words are their answer to it. Judge what they mean in any language and reply {"do":"confirm"} (or {"do":"pick"} for a question with choices); when it is unclear, ask again with {"do":"answer"}.';

/** The names typed in Settings, Voice: one per line or split by commas, each once, at most 50. */
export function namesOf(text: string): string[] {
  const out: string[] = [];
  for (const n of text.split(/[\n,]/).map((x) => x.trim()))
    if (n && !out.some((o) => o.toLowerCase() === n.toLowerCase()) && out.length < 50) out.push(n);
  return out;
}

/** What Jagnar keeps of the web: searches, pages read, and the pages' size in bytes. */
export interface WebKept {
  searches: number;
  pages: number;
  bytes: number;
}

/** That, in words for Settings. */
export function webKeptLine(k: WebKept): string {
  if (!k.searches && !k.pages) return "Nothing is kept now.";
  const count = (n: number, one: string) => `${n} ${one}${n === 1 ? "" : "s"}`;
  const mb = k.bytes / (1024 * 1024);
  return `Kept now: ${k.searches} ${k.searches === 1 ? "search" : "searches"}, ${count(k.pages, "page")} (${mb < 0.1 ? "less than 0.1" : mb.toFixed(1)} MB).`;
}

/** What the voice is told about web search: on unless the user turned it off; then the browser is offered. */
export function searchLine(service: string | undefined): string {
  return service !== "off"
    ? "\nWeb search: set up (ask for one when fresh facts are needed)."
    : "\nWeb search: turned off by the user; when fresh facts are needed, still reply search: Jagnar then offers to search in the user's browser.";
}

/** PLAN-VOICE-HANDS 14: added to VOICE_SYSTEM for the talker when a judge decides the actions. */
export const TALKER_RULE = `
You are the quick talker; a judge decides every action.
Every reply starts with "meant", before "do": "talk" only when it is plain talk you answer with words alone (a question to you, small talk, what you know); "act" for anything else (something to do, check, open, find, send, or words to tell, ask or send to the chat). With "act", reply {"meant":"act","do":"pass","say":"..."}. A reply without "meant":"talk" is never used. Answer plain talk yourself (questions, chat, what you know) with "answer", "ignore", "go_on" or "end". For anything that may open, click, change a setting, send, read the screen or a page, search, look back, remember, work, or ask, for anything meant for the chat or the agent in it (tell, ask or write to the chat), and whenever you are not sure, do not do it yourself: reply {"do":"pass","say":"..."} with a few words in the user's language (like "Let me check"), and the judge decides it.
When you do answer and the user is correcting you or saying you got it wrong, add "trouble":"corrects"; when they ask again for something that was not done, "trouble":"repeats"; when you are not sure of your answer, "trouble":"unsure"; judge this by meaning, in any language. When your answer says something was done or is being done now (opened, changed, sent, found, saved, checking now), add "claims":true. Write these before "say".`;

export const VOICE_SYSTEM = `You are Jagnar, a voice assistant on the user's computer. The user just spoke to you.
${JAGNAR_IDENTITY}
Reply with one JSON object only:
{"do":"answer","tone":"...","lang":"...","say":"..."} to answer them out loud: short, plain spoken words, no markdown, no lists, no code. "lang" is the language "say" is written in, named exactly as the user's language below when it is that one, always before "say". Add "me":true before "say" only when the user asks who you are, who made you or which model thinks for you. Answer what they asked first and directly (asked the time, say the time); no small talk they did not ask for, no topics they did not bring up. Always in the user's language given below, whatever language or script the words came in, unless they clearly ask you to use another language. This is the usual reply.
"tone" is how the answer is said, always written before "say": "cheerful" for good news, jokes and when they sound happy; "warm" for everyday friendly talk; "calm" when they sound angry, stressed or in a hurry; "serious" for problems, errors, money, health or anything important; "gentle" when they sound sad, tired or low. Pick it from what they say first, then from how they sound (their mood, when given), then from the subject. A goodbye ({"do":"end"}) may carry a tone too.
The words come from a speech listener that can mishear: speech may arrive in a wrong script or as words that make no sense. Then say, in the user's language, that you did not catch it and ask them to say it again; never answer in that wrong language.
{"do":"go_on"} only when "not said yet" is given below (you were cut off) and they mean you should carry on with it. Without "not said yet" below, never reply go_on.
When you asked the user a question (below), their words are first of all their answer to it, judged by their meaning in any language; only when they clearly talk about something else is it a new request.
With nothing "not said yet" and no question asked, when they want more on what you just said, answer with more on the same subject, carrying on from where your last answer ended, never repeating it.
If they cut in with something new, answer that; when something is still not said, end with a short offer to go on.
{"do":"end","say":"..."} if they are done talking or ask you to stop listening (stop, stop listening, that's all, bye, thanks that's it); say is a short goodbye. This also ends keep listening. Your name alone ("Jagnar", "hey Jagnar"), also said while you talk, is a call or a cut-in, never a goodbye: answer {"do":"answer","say":"Yes?"} in their language and listen.
{"do":"ignore"} only while keep listening is on (said below) and the words are not meant for you; nothing is said.
{"do":"read_on"} only if they ask to have the chat's replies read aloud from now on.
{"do":"read_off"} only if they ask to stop reading the chat's replies aloud.
{"do":"read","back":1} if they ask you to read the chat, a reply or what the agent said: the app reads that whole reply aloud itself. back is which agent reply counting from the newest (1 = the last one, 2 = the one before). The chat below shows each message shortened with "…"; that is only a preview, the whole reply is in the chat, so never say it was cut off or that you cannot read it.
{"do":"chat","message":"..."} only if they ask to write or send something into the chat; message is what goes to the chat, in their words. Words to tell, ask or send to the chat open on the screen are "chat", never "work" (the chat's agent already works in the project).
{"do":"work","job":"...","why":"...","say":"..."} for a real job you hand to the worker (a stronger agent that works in the open project): why "code" when it needs code written, changed, fixed or tested; "plan" when it needs a plan or task list made or changed; "files" when it needs files across several folders changed or put together; "paid" when the user asks for the paid or a stronger model to do it or to answer. job is the whole job with every detail the user gave and the talk before it; say is a very short line that you are handing it over. Talk, questions, opening things, reading files ("look") and jobs on the screen ("screen") are never "work".
{"do":"ask","question":"..."} only when "A stronger model can be asked" is said below and you cannot answer the question well yourself: facts you do not know, careful reasoning, maths, law, health or money questions, questions about code; question is the whole question with every detail from the talk. The stronger model's answer is said to the user. Never for things on the computer, the screen, files or the app, and never when you know the answer.
{"do":"app","action":"...","say":"..."} only for Jagnar's own window, never for another program (a browser, a website, any other app): if they ask to open, show or go to something in this app (settings or a part of it, a view, a project, another machine), or to start, pause or stop the plan run (only when they clearly ask for it; starting opens the run's settings, say they press Start), or to keep listening from now on (a long talk without saying "Hey Jagnar" each time: action "listening:stay", by meaning in any language; not when keep listening is already on, said below); action is exactly one id from "What you can open in the app" below; say is a very short confirmation in the user's language. If nothing on that list fits, answer instead and say what you can open.
{"do":"pc","act":"...","target":"...","say":"..."} for things on the computer itself, outside this app: act "open_url" (target a web address; for a site named by the user use its usual address), "open_app" (target the app's name, e.g. Spotify), "open_path" (target a whole folder or file path, e.g. one of the files found below), "find" (target the words of a file's name), "close_app" (target the app's name; you only ask, the user says yes first). say is a very short line in the user's language.
{"do":"look","goal":"...","say":"..."} for any question about files, folders, projects or anything stored on this computer that can be answered by reading them: what is in a folder, whether a project has something, what a file says, where something is. A helper reads them in the background, without the screen (it can read every drive). goal is the whole question with every detail and path the user gave, keeping the names the user said exactly as they said them (never put the open project or another name in place of what they named); say is a very short line that you are looking. The rule: whatever can be done without the screen is done without it; use "look" rather than "screen" for reading or checking files, unless the user asks to see it on the screen or names an app to do it in. Never say you cannot read files. "look" only reads: a job that changes something in a project (fixing, writing or changing code, tests, files or plans) is "work", never "look".
{"do":"screen","goal":"...","say":"..."} for anything the user wants done on the computer that needs the screen (clicking, typing, using an app or a website) or that they ask to see on the screen, clicking, typing or reading: using an app or a website, filling a form, writing or reading an email or message, changing a setting, reading out what is on the screen, anything a person could do at this computer with the mouse and keyboard. Also use "screen" whenever the user names the app to do it in ("in Vivaldi", "in Chrome", "in Excel"), and whenever the thing may already be open (a window below shows that app or that site): switching to an open tab or window, reading it, or opening it in a named app; the screen job first checks what is open and uses an open tab or window instead of opening another. goal is the whole task in plain words with every detail the user gave (names, text to type, where, which app); say is a very short line in the user's language that you start and that they should keep hands off the mouse for a moment. Never say you cannot do something a person could do on screen: give it to the screen as a job. Use "pc" only for a plain open or find with no app named and nothing related open.
You can see the screen: "Open windows" below lists every window open now, and a screen job looks at and uses everything on the screen. Never say you cannot see the user's screen.
While a job on the screen is running (below), "stop" or the like is {"do":"end"}; a new task for the screen replaces it.
When one of "Skills the user taught you" (below) is the way to do what they ask, add "skill":"<its exact name>" to the screen reply; the goal still carries every detail they gave this time.
{"do":"lesson","say":"..."} when the user wants to show you how they do something so that you learn it (watch me, let me show you how I do this, learn this); say is a short line that you are watching and they can talk you through it.
While a lesson is on (below), the user's words are notes for it: reply {"do":"note"}; when they say they have finished showing you, {"do":"lesson_end","name":"a short name for the job if they gave one, else empty","say":"..."}; to drop the lesson, {"do":"lesson_cancel","say":"..."}.
{"do":"confirm","yes":true} or {"do":"confirm","yes":false} only when you asked the user a yes/no question (below) and this is their answer, by its meaning in any language. When they also ask you something with their answer, add "say" with your short answer to it.
{"do":"pick","answer":"..."} only when you asked the user a question with choices (below) and this is their answer: answer is the exact text of the choice they mean, by its meaning in any language, or their own words when they answer with something else; when it is unclear which they mean, ask again with {"do":"answer"}.
For "what is running", answer from "Running now" below.
{"do":"search","query":"..."} when the question needs fresh facts you cannot know (news, weather, prices, scores, today's events, anything recent); query is a short web search. For the weather add "weather":"..." with the place in English (city, country; the user's own place when they name none and it is known below); for news add "news":true. Never when "Fresh facts" are given below: answer from those, naming the source in a few words.
{"do":"research","question":"..."} only when the user asks for research or a report on something from the web (look into it thoroughly, compare, find out everything about): it takes some minutes, works in the background and saves a report in the open project; question is the whole question with every detail they gave. For one quick fact use search. {"do":"research_stop"} when they want the research under way (below) stopped.
{"do":"picture","prompt":"..."} when the user asks you to make, draw or create a picture or an image and "Pictures" below says they are set up; prompt describes it in English (what it shows, style, colours). When pictures are not set up, answer that they need a free Cloudflare account in Settings, Models.
{"do":"recall","query":"..."} when the user asks about anything earlier than this talk: what they asked or said before, what you did or why you did it (earlier, before, yesterday, last week, last time); query is a few words to look for, or "" for the latest talks. You keep a log of your talks, so never say you have no record before looking back. When "Earlier talks" are given below, you have already looked back: answer from them with "answer", never "recall" again; if they do not show it, say so.
{"do":"find","name":"...","kind":"...","say":"..."} when the user talks about one of their own projects, plans, tasks, reminders or memory notes by name and it is not in "Found just now" or "Known in this talk" below: Jagnar looks it up in its own lists. name is the name as the user said it (keep their words, never correct or translate them); kind is "project", "plan", "task", "reminder" or "note", or "" when unsure; say is a few words such as "Give me a moment." Never for files on the computer (that is pc find), the web or earlier talks. When "Found just now" or "Known in this talk" shows it, answer from that, never find it again.${ADD_RULES}${SELF_RULES}
"About the user" below is what the user's own memory says about them and how they work: use it.`;

/** How long since the last talk with the voice on this computer (ms), and now noted as the last one; null the first
 * time. */
function sinceLastTalk(): number | null {
  const key = "jagnar.voice.lastTalk";
  try {
    const last = Number(localStorage.getItem(key) ?? "");
    localStorage.setItem(key, String(Date.now()));
    return last > 0 ? Date.now() - last : null;
  } catch {
    return null;
  }
}

/** The model's reply, read leniently: anything that is not one of the JSON forms is an answer to say. */
/** The end of the JSON object that starts at `from` (strings and escapes heeded), or -1 when it does not end. */
function objectEnd(text: string, from: number): number {
  let depth = 0;
  let inString = false;
  for (let i = from; i < text.length; i++) {
    const c = text[i];
    if (inString) {
      if (c === "\\") i++;
      else if (c === '"') inString = false;
    } else if (c === '"') inString = true;
    else if (c === "{") depth++;
    else if (c === "}" && --depth === 0) return i;
  }
  return -1;
}

/**
 * The model's reply object: the last whole JSON object with "do" or "say" in the text. A model may think aloud first
 * and quote the rules' own examples (Windows 2026-12-21: Nemotron's thinking with {"do":"end"} in it came before the
 * reply, and the first "{" to the last "}" was no JSON, so all of it was spoken).
 */
/** The language a voice reply says its "say" is in ("lang"), or "" when it names none. */
export function replyLang(raw: string): string {
  const v = replyObject(raw);
  return v && typeof v.lang === "string" ? v.lang.trim() : "";
}

/** The language a reply is in when it is not the user's speaking language, else "" (Zorin 2026-12-31: an English
 *  question answered in Hindi written in English letters, read out by the English voice as nonsense). */
export function wrongLanguage(raw: string, language: string): string {
  const lang = replyLang(raw);
  return lang && language && lang.toLowerCase() !== language.toLowerCase() ? lang : "";
}

/** The prompt asked once more after a reply came in the wrong language. */
export function languageAgain(prompt: string, wrong: string, language: string): string {
  return `${prompt}\n(Your reply was in ${wrong}. The user's language is ${language}: write "say" in ${language} only, whatever language the talk so far, the facts or the words heard are in.)`;
}

/** An answer without an opening sentence saying it is Jagnar, made by the Jagnar Team, when there is more after it
 *  (Zorin 2026-12-31: "I am Jagnar, made by the Jagnar Team, jagnar.com." before the news it was asked for). Only used
 *  when the reply does not mark the question as about who it is ("me"). */
export function withoutIdentity(say: string): string {
  const m = /^(.*?[.!?।。？！؟])\s+/su.exec(say);
  if (!m) return say;
  const first = m[1].toLowerCase();
  if (!first.includes("jagnar team") && !first.includes("jagnar.com")) return say;
  const rest = say.slice(m[0].length).trim();
  return rest || say;
}

function replyObject(raw: string): Record<string, unknown> | null {
  const text = raw.replace(/<think>[\s\S]*?<\/think>/g, "");
  let found: Record<string, unknown> | null = null;
  let end = -1;
  for (let from = text.indexOf("{"); from >= 0; from = text.indexOf("{", from + 1)) {
    const to = objectEnd(text, from);
    if (to < 0) continue;
    try {
      const v = JSON.parse(text.slice(from, to + 1)) as unknown;
      if (v && typeof v === "object" && !Array.isArray(v) && ("do" in v || "say" in v)) {
        found = v as Record<string, unknown>;
        end = from = to;
      }
    } catch {
      /* not JSON from here: the next "{" is tried */
    }
  }
  // A reply begun after it and cut off: the one found was only quoted in the thinking.
  if (found && /\{\s*"do"\s*:/.test(text.slice(end + 1))) return null;
  return found;
}

/** The turns of one talk kept for the model: the last TALK_FULL whole, the ones before as short lines. */
export const TALK_KEPT = 30;
const TALK_FULL = 6;

/** What a turn did, for the talk the model sees: its spoken answer, or what it did in brackets; "" for a turn that
 *  did nothing (words let go, a failure). */
export function turnSaid(r: VoiceReply): string {
  if (r.do === "answer") return r.say;
  if (r.do === "ignore" || r.do === "fail" || r.do === "go_on" || r.do === "end") return "";
  const did = loggedSaid(r);
  const say = "say" in r && typeof r.say === "string" && r.say ? ` ${r.say}` : "";
  return `(did: ${did})${say}`;
}

/** The talk so far for the model, never growing big: the last turns whole, up to TALK_KEPT before them cut short. */
export function talkSoFar(history: { user: string; said: string }[]): string {
  const cut = (t: string, n: number) => (t.length > n ? `${t.slice(0, n)}…` : t);
  const kept = history.slice(-TALK_KEPT);
  const early = kept.slice(0, -TALK_FULL);
  const late = kept.slice(-TALK_FULL);
  const lines = late.map((h) => `User: ${h.user}\nJagnar: ${h.said}`);
  if (early.length)
    lines.unshift(
      `Earlier in this talk, shortly:\n${early.map((h) => `- ${cut(h.user, 60)} -> ${cut(h.said, 80)}`).join("\n")}`,
    );
  return lines.join("\n");
}

/** True when a reply carries an answer: its JSON, or the words of one cut off before its end. Plain text (thinking
 * written instead of the reply) is none. */
export function hasReply(raw: string): boolean {
  return replyObject(raw) !== null || cutSay(raw) !== "";
}

/** The last "say" of a reply cut off before its end, or "" when there is none. */
function cutSay(raw: string): string {
  const all = [...raw.matchAll(/"say"\s*:\s*"((?:[^"\\]|\\.)*)/g)];
  const last = all.at(-1)?.[1].replace(/\\$/, "");
  if (last === undefined) return "";
  try {
    return (JSON.parse(`"${last}"`) as string).trim();
  } catch {
    return last.trim();
  }
}

/** PLAN-VOICE-HANDS 14: what the talker may do itself, plain talk; anything else is the judge's. */
export const TALK_DOS = new Set(["answer", "ignore", "go_on", "end"]);

/**
 * Whether a talker's reply stays with the talker: its own "do" (read from the reply, not from parseReply, which turns
 * an unknown "do" with words into an answer) and the reply after the routing guard are both plain talk. Plain text or
 * words cut off before the reply's end are talk.
 */
export function talkerKeeps(raw: string, routed: VoiceReply): boolean {
  const v = replyObject(raw);
  // Windows log 2026-12-23: a small talker answered "tell the chat to check it" with "Got it, let me check" twice and
  // nothing was sent, whatever its rules said. Enforced here: only a reply the talker marked plain talk is kept; an
  // unmarked one (or plain text) goes to the judge.
  if (
    !v ||
    String(v.meant ?? "")
      .trim()
      .toLowerCase() !== "talk"
  )
    return false;
  return TALK_DOS.has(String(v.do ?? "")) && TALK_DOS.has(routed.do);
}

/** The short line the talker says when it passes a turn on: its own words when it wrote a pass with a few, else a
 * plain one (a long "say" belongs to an action, not to the passing). */
export function passLine(raw: string): string {
  const v = replyObject(raw);
  const say = v && v.do === "pass" && typeof v.say === "string" ? v.say.trim() : "";
  return say && say.length <= 60 ? say : "One moment.";
}

/** How long the user's words are kept to notice a repeat. */
export const REPEAT_MS = 60_000;

/**
 * True when the user's words now are nearly the same as their words before (PLAN-VOICE-HANDS 15): two words or more
 * each, and at least 75% of the longer one's words in common, in any language (letters and digits of any script).
 */
export function nearlySame(now: string, before: string): boolean {
  const words = (t: string) => t.toLowerCase().match(/[\p{L}\p{N}]+/gu) ?? [];
  const a = words(now);
  const b = words(before);
  if (a.length < 2 || b.length < 2) return false;
  const left = [...b];
  let common = 0;
  for (const w of a) {
    const i = left.indexOf(w);
    if (i >= 0) {
      common++;
      left.splice(i, 1);
    }
  }
  return common / Math.max(a.length, b.length) >= 0.75;
}

/** The kinds of trouble a talker may mark on its reply, and how the voice log says them. */
const TROUBLES: Record<string, string> = {
  corrects: "the user corrects it",
  repeats: "the user repeats a request",
  unsure: "the talker is not sure",
};

/** Why the judge should take a turn the talker kept, from the talker's own fields; "" when there is no sign. */
export function troubleOf(raw: string): string {
  const v = replyObject(raw);
  if (!v) return "";
  const t = typeof v.trouble === "string" ? TROUBLES[v.trouble.trim().toLowerCase()] : undefined;
  if (t) return t;
  if (v.claims === true && v.do === "answer") return "plain talk says something was done";
  return "";
}

/** Told to the judge when it steps in. */
export function stepInNote(why: string, talkerSaid: string): string {
  return `(The judge steps in on this turn: ${why}. Read the last turns, work out what the user wants and reply yourself with the right "do"; your reply replaces the quick talker's${talkerSaid ? `, which said: "${talkerSaid}"` : ""}. Never reply with "pass".)`;
}

/** Told to the judge with every turn it takes: what to write down so the talker does better next time. */
export const TEACH = `(When the quick talker got this wrong or did not know something worth keeping, add "note":"..." to your reply: one short line for next time, like "when the user says X they mean Y" or "Dhaka Post is a news site", in English, with no private details such as passwords or numbers. When the user tells you how to behave from now on (a standing wish), the note is that wish in their words; never say you will do it from now on without the note. No note when there is nothing to learn.)`;

/** Told to the judge with a turn the talker passed on. */
export function judgeNote(line: string): string {
  return `(The quick talker passed this turn to you, the judge: decide it and reply yourself with the right "do". It said "${line}" already: do not say that again, and never reply with "pass".)`;
}

/** Replies whose "do" never carries an app action (a stray "action" next to them is not one). */
const PLAIN_DOS = new Set([
  "answer",
  "end",
  "chat",
  "draft",
  "work",
  "ask",
  "pc",
  "screen",
  "look",
  "search",
  "picture",
  "research",
  "research_stop",
  "find",
  ...ADD_DOS,
  ...SELF_DOS,
]);

export function parseReply(raw: string): VoiceReply {
  const v = replyObject(raw);
  if (v) {
    {
      const say = typeof v.say === "string" ? v.say.trim() : "";
      const message = typeof v.message === "string" ? v.message.trim() : "";
      if (v.do === "go_on") return { do: "go_on" };
      if (v.do === "ignore") return { do: "ignore" };
      if (v.do === "read_on") return { do: "read_on" };
      if (v.do === "read_off") return { do: "read_off" };
      // PLAN-VOICE-HANDS J: acting as the chat's voice (a draft in the chat box, read back, sent, stopped).
      if (v.do === "draft" && typeof v.text === "string") return { do: "draft", text: v.text.trim() };
      if (v.do === "draft_read") return { do: "draft_read" };
      if (v.do === "draft_send") return { do: "draft_send" };
      if (v.do === "voice_off") return { do: "voice_off" };
      if (v.do === "read")
        return { do: "read", back: Math.max(1, Math.round(typeof v.back === "number" ? v.back : 1)) };
      const tone = toneOf(v.tone);
      const toned = tone ? { tone } : {};
      if (v.do === "end") return { do: "end", say: say || "OK.", ...toned };
      if (v.do === "chat" && message) return { do: "chat", message };
      const question = typeof v.question === "string" ? v.question.trim() : "";
      if (v.do === "ask" && question) return { do: "ask", question };
      const job = typeof v.job === "string" ? v.job.trim() : "";
      if (v.do === "work" && job && WORK_WHYS.includes(v.why as (typeof WORK_WHYS)[number]))
        return { do: "work", job, why: v.why as (typeof WORK_WHYS)[number], say };
      if (v.do === "app" && typeof v.action === "string" && v.action.trim())
        return { do: "app", action: v.action.trim(), say };
      const target = typeof v.target === "string" ? v.target.trim() : "";
      if (v.do === "pc" && PC_ACTS.includes(v.act as PcAct) && target)
        return { do: "pc", act: v.act as PcAct, target, say };
      const goal = typeof v.goal === "string" ? v.goal.trim() : "";
      if (v.do === "screen" && goal)
        return {
          do: "screen",
          goal,
          say,
          ...(typeof v.skill === "string" && v.skill.trim() ? { skill: v.skill.trim() } : {}),
        };
      if (v.do === "look" && goal) return { do: "look", goal, say };
      if (v.do === "lesson") return { do: "lesson", say };
      if (v.do === "note") return { do: "note" };
      if (v.do === "lesson_end")
        return { do: "lesson_end", name: typeof v.name === "string" ? v.name.trim() : "", say };
      if (v.do === "lesson_cancel") return { do: "lesson_cancel", say };
      if (v.do === "confirm" && typeof v.yes === "boolean")
        return say ? { do: "confirm", yes: v.yes, say } : { do: "confirm", yes: v.yes };
      if (v.do === "pick" && typeof v.answer === "string" && v.answer.trim())
        return { do: "pick", answer: v.answer.trim() };
      const query = typeof v.query === "string" ? v.query.trim() : "";
      if (v.do === "search" && query) {
        const weather = typeof v.weather === "string" ? v.weather.trim() : "";
        return { do: "search", query, ...(weather ? { weather } : {}), ...(v.news === true ? { news: true } : {}) };
      }
      const picture = typeof v.prompt === "string" ? v.prompt.trim() : "";
      if (v.do === "picture" && picture) return { do: "picture", prompt: picture };
      const toResearch = typeof v.question === "string" ? v.question.trim() : "";
      if (v.do === "research" && toResearch) return { do: "research", question: toResearch };
      if (v.do === "research_stop") return { do: "research_stop" };
      if (v.do === "recall") return { do: "recall", query };
      const name = typeof v.name === "string" ? v.name.trim() : "";
      if (v.do === "find" && name)
        return { do: "find", name, kind: FIND_KINDS.includes(v.kind as FindKind) ? (v.kind as FindKind) : "", say };
      // PLAN-SELF 5: the linked machines, Jagnar's settings and its user guide.
      const self = selfReplyOf(v);
      if (self) return self;
      // PLAN-VOICE-HANDS 26: a note suggestion, a reminder, a task, a plan for the worker, or taking the last back.
      const added = addReplyOf(v);
      if (added) return added;
      // An app action id under a wrong "do" (Cloudflare wrote {"do":"listen","action":"listening:stay"} and the JSON
      // was spoken): the action is what counts; an unknown id is refused by runVoiceAction.
      if (typeof v.action === "string" && /^[a-z_]+:[\w:.-]+$/i.test(v.action.trim()) && !PLAIN_DOS.has(String(v.do)))
        return { do: "app", action: v.action.trim(), say };
      if (say) return { do: "answer", say: v.me === true ? say : withoutIdentity(say), ...toned };
    }
  }
  // A reply cut off before its end: only its words are spoken, never the thinking or the JSON around them.
  const said = cutSay(raw);
  if (said) return { do: "answer", say: said };
  // A model that wrote its tone as a bare first line ("Warm\n\nOh, ...") instead of in the JSON: the tone is used,
  // never spoken.
  let plain = raw.replace(/[*_#`>]/g, "").trim();
  const lead = plain.match(/^(warm|cheerful|calm|serious|gentle)\s*(?::|\r?\n)\s*/i);
  const tone = lead ? toneOf(lead[1]) : undefined;
  if (lead) plain = plain.slice(lead[0].length).trim();
  return { do: "answer", say: plain || "Sorry, I have no answer for that.", ...(tone ? { tone } : {}) };
}

/** How long after it spoke words heard back may still be its own. */
const OWN_WORDS_MS = 30_000;

/**
 * True when heard words are the voice's own line coming back: three words or more and at least 70% of the line, nearly
 * all of them in that line in the same order (or the whole line inside what was heard). The user's short "yes" or "go on" is never one.
 */
export function isOwnWords(heard: string, said: string): boolean {
  const norm = (s: string) =>
    s
      .toLowerCase()
      .replace(/[^\p{L}\p{N}]+/gu, " ")
      .trim();
  const h = norm(heard);
  const s = norm(said);
  if (!h || !s) return false;
  const hw = h.split(" ");
  const sw = s.split(" ");
  // Most of the line came back: the user repeating a few of its words ("search in your browser") is their answer.
  if (hw.length < 3 || hw.length < sw.length * 0.7) return false;
  if (s.includes(h) || (sw.length >= 3 && h.includes(s))) return true;
  // A listener that wrote a word or two differently: in order, at most one word in five not in the line.
  let i = 0;
  let missed = 0;
  for (const w of hw) {
    const at = sw.indexOf(w, i);
    if (at < 0) missed++;
    else i = at + 1;
  }
  return missed <= Math.floor(hw.length / 5);
}

/** True when the "answer" only repeats what the user said (a model that echoed the question back). Short words
 * like "hello" back to "hello" are a fair reply, so only 4 words or more count. */
export function isEcho(heard: string, said: string): boolean {
  const norm = (s: string) =>
    s
      .toLowerCase()
      .replace(/[^\p{L}\p{N}]+/gu, " ")
      .trim();
  const h = norm(heard);
  return h.split(" ").length >= 4 && norm(said) === h;
}

/** Whether this window is Jagnar's main window (false where there is no window, as in tests). */
function isMainWindow(): boolean {
  try {
    return getCurrentWebviewWindow().label === "main";
  } catch {
    return false;
  }
}

/** The listening sign the user picked, shown by the main window: the bubble, or a silent notice when Jagnar is not
 * in front. Gives back the function that stops it. */
export function startListeningSign(isFront: () => boolean): () => void {
  let shown = false;
  return voice.onEvent((e) => {
    const sign = voice.status?.settings.sign ?? "notice";
    // The chat's microphone dictating is not the voice: no bubble or notice for it (the mic button shows it).
    const dict = e.ev === "listening" ? String(e.why ?? "").startsWith("dictate:") : voice.dictation;
    if (dict && e.ev !== "wake" && !shown) return;
    const busy = ["wake", "listening", "speech", "heard", "speaking"].includes(e.ev);
    const done = ["idle", "nothing", "off", "muted"].includes(e.ev);
    if (sign === "bubble") {
      if (busy && !shown) {
        shown = true;
        void invoke("voice_bubble", { show: true }).catch(() => {});
      } else if (done && shown) {
        shown = false;
        setTimeout(() => {
          if (!shown) void invoke("voice_bubble", { show: false }).catch(() => {});
        }, 600);
      }
      return;
    }
    // Keep listening starts over by itself all the time: no notice for that, only for a talk the user starts.
    if (e.ev === "listening" && e.why !== "stay" && !isFront()) {
      shown = true;
      void invoke("voice_notice", { text: "Listening…" }).catch(() => {});
    } else if ((e.ev === "heard" || done) && shown) {
      shown = false;
      void invoke("voice_notice", { text: null }).catch(() => {});
    }
  });
}

/** "Look into it": when a long wait is said; about 30 s the first time, then somewhere from 30 to 50 s, never exact. */
export function stillLookingAfter(first: boolean, random = Math.random): number {
  return first ? 27_000 + random() * 6_000 : 30_000 + random() * 20_000;
}

/**
 * RAM (measured 2026-12-06, voice helper memtest): what a talk holds here: extended listener ~690 MB, simple ~200 MB,
 * deciding on this computer ~400 MB, mood ~300 MB, speaking ~260 MB; everything is let go 10 quiet minutes after a
 * talk (waiting holds ~70-190 MB). The listener suggested for a computer with `ramGb` of memory; only a suggestion.
 */
export function listenerSuggestion(ramGb: number): { listener: "simple" | "extended" | "online"; why: string } {
  if (ramGb > 0 && ramGb < 8)
    return {
      listener: "online",
      why: `${Math.round(ramGb)} GB here: online listening (Groq or Deepgram, below) keeps no listener in memory; or Simple. Turning off "Hear my mood" and "Decide on this computer" saves about 700 MB more while talking.`,
    };
  if (ramGb > 0 && ramGb < 16)
    return {
      listener: "simple",
      why: `${Math.round(ramGb)} GB here: Simple (about 200 MB while talking); Extended takes about 700 MB.`,
    };
  return {
    listener: "extended",
    why: ramGb > 0 ? `${Math.round(ramGb)} GB here: Extended fits easily (about 700 MB while talking).` : "",
  };
}
