/**
 * Chat handover (24s): a chat whose context has grown past the limit goes on in a new session. The agent at work
 * finishes the edit in hand and answers with a handover note; the new session starts from the note and the last
 * request, and the chat shows both sessions as one timeline.
 */
import type { Item } from "./events";

/** How the request for a note starts (the conversation shows it as a line, not as the user's words). */
export const CHAT_HANDOVER_MARK = "(Jagnar: chat handover.";
/** How the new session's first message starts (shown as the "New session" line with the note). */
export const CHAT_RESUME_MARK = "(Jagnar: this chat goes on from an earlier session.";
/** The first line of the agent's note. */
export const NOTE_HEAD = "Handover note";
/** "Not now" holds the bar back until the context has grown by this much again. */
export const OFFER_AGAIN_AFTER = 50_000;

export const tokensK = (n: number) => `${Math.round(n / 1000)}k`;

/** Whether the chat should offer (or start) a handover now. */
export function chatHandoverDue(
  context: number,
  setting: { when: "ask" | "auto" | "off"; limit: number },
  chatOff: boolean,
  notNowAt: number,
): boolean {
  if (setting.when === "off" || chatOff || setting.limit <= 0 || context < setting.limit) return false;
  return !notNowAt || context >= notNowAt + OFFER_AGAIN_AFTER;
}

/**
 * The handover limit a session follows, for the stats line: a plan step's session the run's limit (0: off), any other
 * chat the chat handover's; null when no handover applies (off, this chat set to never, or no limit).
 */
export function contextLimit(
  planLimit: number | null,
  setting: { when: "ask" | "auto" | "off"; limit: number },
  chatOff: boolean,
): number | null {
  if (planLimit !== null) return planLimit > 0 ? planLimit : null;
  return setting.when === "off" || chatOff || setting.limit <= 0 ? null : setting.limit;
}

/**
 * What the agent is told: finish the edit in hand, then answer with a short note a new session can work from (the
 * user's own words and an index of every turn go to it by themselves). The master writes it (chat_handover.rs
 * `request`); this mirror is kept the same.
 */
export function chatHandoverRequest(context: number): string {
  return (
    `${CHAT_HANDOVER_MARK} This session's context is now about ${tokensK(context)} tokens; a new session takes the ` +
    `chat over so the work stays focused and the cost stays down. Finish the edit you are making so no file is left ` +
    `half-written or broken; do not start anything new. Then answer with a handover note only, starting with the ` +
    `line "${NOTE_HEAD}", that a new session can work from without guessing: the goal; what is done and checked; ` +
    `what is left, in order; anything half-way; decisions and their reasons; traps in the code you learned. Keep ` +
    `it short: the new session also gets the user's own words word for word and an index of every turn with the ` +
    `files it changed, so do not repeat those. Nothing else after the note.)`
  );
}

const NEXT_START = "\n\nThe user's new message, which says what comes next:\n\n";
const NEXT_END = "\n\nUse the note as your memory of the earlier session.";
/** How the owner's own words start after the note in a resume message (PLAN-JUDGE-CHAT step 9). */
export const OWNER_WORDS_HEAD = "# The owner's own words from the earlier session";

/**
 * The new session's first message: the note, the owner's own words and the index of the old chat (`background`,
 * built by the master), the last request, and how to go on. With the user's new message (a reopened starred chat,
 * 24s part 3) it is answered in this same turn; the note is background, not a task list. The master writes it
 * (chat_handover.rs `resume_prompt`); this mirror is kept the same.
 */
export function chatResumePrompt(note: string, lastRequest: string, was: number, next = "", background = ""): string {
  const head =
    `${CHAT_RESUME_MARK} It handed over at about ${tokensK(was)} tokens of context.)\n\n${note.trim()}` +
    (background.trim() ? `\n\n${background.trim()}` : "");
  if (next.trim())
    return (
      `${head}${NEXT_START}${next.trim()}${NEXT_END} Check what it calls done only where this message needs it, ` +
      `and do only what this message asks.`
    );
  return (
    `${head}\n\n` +
    (lastRequest.trim() ? `The user's last request in that session:\n\n${lastRequest.trim()}\n\n` : "") +
    `Read the files the note names and check that what it calls done really is (fix it if not). Then go on with ` +
    `what is left; do not redo what is done and correct. If nothing is left, say so briefly and wait for the user.`
  );
}

/**
 * Reads a resume message back: the note, the size it handed over at, and the user's new message sent with it
 * (empty when none). Null: not a resume message.
 */
export function parseResume(text: string): { note: string; was: number; next: string } | null {
  if (!text.startsWith(CHAT_RESUME_MARK)) return null;
  const was = Number(/about (\d+)k tokens/.exec(text)?.[1] ?? 0) * 1000;
  const body = text.slice(text.indexOf(")") + 1).trim();
  // The note ends where the owner's words from the earlier session start (step 9), when they follow it.
  const words = body.indexOf(`\n\n${OWNER_WORDS_HEAD}`);
  const n = body.indexOf(NEXT_START);
  if (n >= 0) {
    const rest = body.slice(n + NEXT_START.length);
    const e = rest.lastIndexOf(NEXT_END);
    const noteEnd = words >= 0 && words < n ? words : n;
    return { note: body.slice(0, noteEnd).trim(), was, next: (e >= 0 ? rest.slice(0, e) : rest).trim() };
  }
  if (words >= 0) return { note: body.slice(0, words).trim(), was, next: "" };
  const end = body.indexOf("\n\nThe user's last request in that session:");
  const end2 = body.indexOf("\n\nRead the files the note names");
  const cut = end >= 0 ? end : end2 >= 0 ? end2 : body.length;
  return { note: body.slice(0, cut).trim(), was, next: "" };
}

/**
 * The note the agent wrote: its text after the request (from the "Handover note" line when there is one). Without
 * one (the agent did not answer, or was stopped), the conversation's end stands in for it.
 */
export function noteAfter(items: Item[], requestIndex: number, fallback: () => string): string {
  const texts = items
    .slice(requestIndex + 1)
    .filter((i): i is Extract<Item, { kind: "text" }> => i.kind === "text" && !i.live)
    .map((i) => i.text);
  const all = texts.join("\n\n");
  const at = all.lastIndexOf(NOTE_HEAD);
  const note = (at >= 0 ? all.slice(at) : all).trim();
  return note.length >= 40 ? note : fallback();
}

/** The user's last request before index `before` (their own words, not Jagnar's lines). */
export function lastRequest(items: Item[], before: number): string {
  for (let i = Math.min(before, items.length) - 1; i >= 0; i--) {
    const x = items[i];
    if (x.kind === "user") return x.text;
  }
  return "";
}

/** The chain of a chat, oldest first: each session and the ones it goes on from (stops at a loop or a gap). */
export function chainOf<T extends { id: string; continues_from?: string | null }>(sessions: T[], id: string): T[] {
  const byId = new Map(sessions.map((s) => [s.id, s]));
  const out: T[] = [];
  const seen = new Set<string>();
  let s = byId.get(id);
  while (s && !seen.has(s.id)) {
    seen.add(s.id);
    out.unshift(s);
    s = s.continues_from ? byId.get(s.continues_from) : undefined;
  }
  return out;
}

/** The chats to list: a session another one goes on from is shown through that one. */
export function chatsOnly<T extends { id: string; continues_from?: string | null }>(sessions: T[]): T[] {
  const continued = new Set(sessions.map((s) => s.continues_from).filter((x): x is string => !!x));
  return sessions.filter((s) => !continued.has(s.id));
}

/**
 * The chat a project opens on in this window: the one it was on here, while it still exists; else the project's newest
 * chat (sessions come newest first), so a project whose chats were all started elsewhere (another window, the phone)
 * does not open on an empty chat. Null when the project has none.
 */
export function chatToOpen<T extends { id: string; continues_from?: string | null }>(
  sessions: T[],
  remembered: string | null,
): string | null {
  if (remembered && sessions.some((s) => s.id === remembered)) return remembered;
  return chatsOnly(sessions)[0]?.id ?? null;
}

/**
 * The session list's two groups (24s part 2): starred chats under Saved on top, the rest below, both in the order
 * given. A filter keeps the chats whose title holds every word of it (any case).
 */
export function chatGroups<T extends { title: string; saved?: boolean }>(
  chats: T[],
  filter = "",
): { saved: T[]; rest: T[] } {
  const words = filter.toLowerCase().split(/\s+/).filter(Boolean);
  const shown = chats.filter((c) => words.every((w) => c.title.toLowerCase().includes(w)));
  return { saved: shown.filter((c) => c.saved), rest: shown.filter((c) => !c.saved) };
}

/** Below this much context a reopened starred chat simply resumes: a note would cost about what it saves. */
export const REOPEN_FRESH_FROM = 40_000;

/**
 * Reopening a starred chat (24s part 3): a heavy one that is no longer live goes on in a fresh session from a note,
 * not by re-reading its whole context. Plan steps and live sessions resume as they are, and so does every chat when
 * Chat handover is Off, or this chat when it was set to "Never in this chat".
 */
export function reopenFresh(
  s: { saved?: boolean; status: string; handover_off?: boolean },
  context: number,
  planStep: boolean,
  when: "ask" | "auto" | "off",
): boolean {
  return (
    when !== "off" &&
    !s.handover_off &&
    !!s.saved &&
    !planStep &&
    !["running", "waiting", "idle"].includes(s.status) &&
    context >= REOPEN_FRESH_FROM
  );
}

/**
 * A note written on reopening is kept on this computer with the session's line count then: it stands for the chat
 * only while the session has no newer lines (written once, never on every leave).
 */
const noteKey = (id: string) => `jagnar.reopenNote.${id}`;

export function keptNote(store: Pick<Storage, "getItem">, id: string, lines: number): string | null {
  try {
    const v = JSON.parse(store.getItem(noteKey(id)) ?? "null") as { lines?: unknown; note?: unknown } | null;
    return v && v.lines === lines && typeof v.note === "string" && v.note.trim() ? v.note : null;
  } catch {
    return null;
  }
}

export function keepNote(store: Pick<Storage, "setItem">, id: string, lines: number, note: string): void {
  store.setItem(noteKey(id), JSON.stringify({ lines, note }));
}

export function forgetNote(store: Pick<Storage, "removeItem">, id: string): void {
  store.removeItem(noteKey(id));
}

/** What the plan runner knows of a session: `busy` while its run works in it, `limit` for a run's step session. */
export interface PlanSessionInfo {
  busy: boolean;
  limit: number | null;
}

/** A step hands over past this many tokens when its run sets no limit (as the core's plan/guidance.rs). */
export const STEP_HANDOVER_DEFAULT = 80_000;

/**
 * The runner's side: the session the run works in now (`current`, which the core empties between a step's turns, or
 * `workingIn`, the last one it worked in) is busy while the run is; every session of the run's steps, or of its
 * finishing pass, follows the run's handover limit.
 */
export function runSessionInfo(
  id: string,
  run: {
    options: { handoverLimit?: number };
    steps: { attempts: { sessionId: string }[] }[];
    finish?: { sessionId?: string | null };
  } | null,
  busyRun: boolean,
  current: string | null,
  workingIn: string | null,
): PlanSessionInfo {
  const busy = busyRun && (id === current || id === workingIn);
  const ofRun =
    (!!id && (id === current || id === workingIn)) ||
    !!run?.steps.some((st) => st.attempts.some((a) => a.sessionId === id)) ||
    (!!id && run?.finish?.sessionId === id);
  if (!ofRun) return { busy: false, limit: null };
  return { busy, limit: run?.options.handoverLimit ?? STEP_HANDOVER_DEFAULT };
}

/**
 * The chat handover's side: a session, or the one it continues from (a step's chat goes on after a handover), as the
 * runner knows it. A step's chat follows the run's limit; any other chat gets `limit: null` (the default limit).
 */
export function planInfoOf<T extends { id: string; continues_from?: string | null }>(
  s: T,
  sessions: T[],
  info: (id: string) => PlanSessionInfo,
): PlanSessionInfo {
  const first = info(s.id);
  if (first.limit !== null) return first;
  let cur: T | undefined = s;
  for (let i = 0; i < 20 && cur?.continues_from; i++) {
    const from: string = cur.continues_from;
    const found = info(from);
    if (found.limit !== null) return { busy: false, limit: found.limit };
    cur = sessions.find((x) => x.id === from);
  }
  return first;
}

/** What one turn has used so far, by model call (each call's latest usage; the agent repeats it per content block). */
export class TurnUsage {
  #calls = new Map<string, { inn: number; cache: number; out: number }>();

  /** Takes an agent line; true when it carried usage (the sums changed). */
  take(line: string): boolean {
    if (!line.includes('"usage"') || !line.includes('"assistant"')) return false;
    let m: { type?: string; message?: { id?: string; usage?: Record<string, number> } };
    try {
      m = JSON.parse(line);
    } catch {
      return false;
    }
    const u = m?.type === "assistant" ? m.message?.usage : undefined;
    if (!u) return false;
    const id = m.message?.id || `call-${this.#calls.size}`;
    this.#calls.set(id, {
      inn: (u.input_tokens ?? 0) + (u.cache_creation_input_tokens ?? 0),
      cache: u.cache_read_input_tokens ?? 0,
      out: u.output_tokens ?? 0,
    });
    return true;
  }

  sums(): { inn: number; cache: number; out: number } {
    let inn = 0,
      cache = 0,
      out = 0;
    for (const c of this.#calls.values()) {
      inn += c.inn;
      cache += c.cache;
      out += c.out;
    }
    return { inn, cache, out };
  }

  clear(): void {
    this.#calls.clear();
  }
}
