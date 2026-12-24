// PLAN-VOICE-HANDS 9 and 13, when a model fails (a 429, no network, a revoked key, too slow): the next one in its
// role's order answers (owner 2026-12-22). Two roles: the talker (free and quick: Cloudflare Workers AI free ->
// Nemotron free -> the free models in Settings, Models -> the small model on this computer) talks; the judge
// (Gemini free -> the paid agent, last) decides every action. When a role's own list has nobody left, the other
// list answers, so the voice never goes quiet. The switch is said once, not on every turn. A slow or limited one is
// asked again on the next turn; only one that cannot answer (a refused key) is skipped for a while.

import type { Talker } from "$lib/stores/voice.svelte";

/** The talkers, in order: free and quick. */
export const TALKER_ORDER: Talker[] = ["cloudflare", "nemotron", "free", "local"];

/** The judges, in order: the cleverest free one, then the paid agent last. */
export const JUDGE_ORDER: Talker[] = ["gemini", "claude"];

/** A model's role in a voice turn: it talks, or it decides; "review" is the paid agent's reviewer deciding a light
 * paid talker's action (PLAN-VOICE-HANDS 39: only that agent's reviewer model, never a free one). */
export type Role = "talk" | "judge" | "review";

/** How long a talker that failed is skipped before it is tried again. */
export const SKIP_MS = 5 * 60_000;

/** After this long, a talker failing again has its switch said again. */
export const SAY_AGAIN_MS = 30 * 60_000;

/** How long one answer may take before the next talker is asked (the warm and local ones speak while writing). */
export const TALK_TIMEOUT_MS = 20_000;

export const TALKER_NAMES: Record<Talker, string> = {
  nemotron: "Nemotron free",
  cloudflare: "Cloudflare free",
  gemini: "Gemini free",
  free: "the free models",
  local: "the model on this computer",
  claude: "Claude Code",
};

/** Short names for the tag on the big face that shows who talks now (owner 2026-12-21). */
export const TALKER_SHORT: Record<Talker, string> = {
  nemotron: "Nemotron",
  cloudflare: "Cloudflare",
  gemini: "Gemini",
  free: "Free models",
  local: "Local model",
  claude: "Claude",
};

/**
 * The models to try for a role, in order: the chosen one first (always: its failure says why), then the rest of the
 * role's list, then the other role's list, leaving out what is not set up.
 */
export function talkChain(chosen: Talker, can: Record<Talker, boolean>, role: Role = "judge"): Talker[] {
  const order = role === "talk" ? [...TALKER_ORDER, ...JUDGE_ORDER] : [...JUDGE_ORDER, ...TALKER_ORDER];
  return [chosen, ...order.filter((t) => t !== chosen && can[t])];
}

/** Why a talker failed, in a few plain words. */
export function failWords(err: string): string {
  if (/\b429\b|rate.?limit|quota|too many/i.test(err)) return "its free limit is used up for now";
  if (/\b40[13]\b|unauthori[sz]ed|forbidden|invalid.*key|key.*(invalid|revoked)/i.test(err))
    return "its key was refused";
  if (/too slow|timed? ?out|timeout/i.test(err)) return "it is too slow right now";
  if (/no key/i.test(err)) return "it has no key here";
  if (/not set up/i.test(err)) return "it is not set up here";
  return "it cannot be reached";
}

/** Whether a failure means the talker cannot answer at all here (a refused or missing key, not set up), so asking it
 *  again on the next turn is pointless; a slow, limited or unreachable one is asked again on the next turn. */
export function cannotAnswer(err: string): boolean {
  const w = failWords(err);
  return w === "its key was refused" || w === "it has no key here" || w === "it is not set up here";
}

/** One try for the voice log: who and which model, how long, why it failed, and (when it spoke while writing)
 *  when its first words were spoken. */
export function tryLine(t: Talker, model: string, ms: number, err?: string, firstWordsMs?: number): string {
  const who = model ? `${TALKER_NAMES[t]} (${model})` : TALKER_NAMES[t];
  const secs = (ms / 1000).toFixed(1);
  if (err !== undefined) return `${who} failed after ${secs} s: ${err}`;
  const first = firstWordsMs ? `, first words after ${(firstWordsMs / 1000).toFixed(1)} s` : "";
  return `${who} in ${secs} s${first}`;
}

/** The line said once when the voice switches. */
export function fellBackSay(from: Talker, to: Talker, err: string): string {
  return `${TALKER_NAMES[from]} is not answering, ${failWords(err)}, so I am using ${TALKER_NAMES[to]} for now.`;
}

/** A promise that fails with "too slow" after `ms`. */
export function withTimeout<T>(p: Promise<T>, ms: number): Promise<T> {
  return new Promise<T>((resolve, reject) => {
    const t = setTimeout(() => reject(new Error("too slow")), ms);
    p.then(
      (v) => {
        clearTimeout(t);
        resolve(v);
      },
      (e) => {
        clearTimeout(t);
        reject(e);
      },
    );
  });
}

/** Which talkers failed lately (skipped for SKIP_MS) and which switches were said already. */
export class Fallbacks {
  #failed = new Map<Talker, number>();
  #said = new Set<string>();
  #why = new Map<Talker, string>();
  #lastErr = new Map<Talker, string>();

  /** Why `t` last failed (kept for the voice log while it is skipped). */
  why(t: Talker): string {
    return this.#why.get(t) ?? "";
  }

  /** A key or setting changed: every talker is tried again at once. */
  retryAll(): void {
    this.#failed.clear();
  }

  /**
   * Whether `t` is skipped now: it failed within SKIP_MS in a way that asking again cannot fix (a refused key). A
   * slow, limited or unreachable talker is asked again on the next turn (owner 2026-12-21: the paid model answers only
   * the turn that failed, not the next five minutes).
   */
  skipped(t: Talker, now = Date.now()): boolean {
    const at = this.#failed.get(t);
    return at !== undefined && now - at < SKIP_MS && cannotAnswer(this.#lastErr.get(t) ?? "");
  }

  failed(t: Talker, now = Date.now(), why = ""): void {
    if (why) this.#why.set(t, why);
    this.#lastErr.set(t, why);
    // Failing again after a long while is news: the switch is said again.
    const before = this.#failed.get(t);
    if (before !== undefined && now - before >= SAY_AGAIN_MS) this.#forget(t);
    this.#failed.set(t, now);
  }

  #forget(t: Talker): void {
    for (const k of [...this.#said]) if (k.startsWith(`${t}>`)) this.#said.delete(k);
  }

  /** A talker answered: it is tried first again, and a later switch from it is said again. */
  answered(t: Talker): void {
    if (this.#failed.delete(t)) this.#forget(t);
  }

  /** Whether the switch from `from` to `to` is to be said now (once until `from` answers again). */
  sayOnce(from: Talker, to: Talker): boolean {
    const k = `${from}>${to}`;
    if (this.#said.has(k)) return false;
    this.#said.add(k);
    return true;
  }
}

/** A web search the voice does not do itself (turned off in Settings, Voice, or it did not work): Jagnar asks first
 * and, on a yes, opens the search in the user's browser directly (one act, no screen reading: owner 2026-12-21, a
 * screen job for this took 2 minutes). */
export function browserSearch(query: string, off = false): { question: string; url: string } | null {
  if (!query.trim()) return null;
  return {
    question: off
      ? "My web search is turned off. Shall I search in your browser?"
      : "My search did not work just now. Shall I search in your browser?",
    url: `https://www.google.com/search?q=${encodeURIComponent(query.trim())}`,
  };
}
