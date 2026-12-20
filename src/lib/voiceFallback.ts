// PLAN-VOICE-HANDS 9, when the model that talks fails (a 429, no network, a revoked key, too slow): the next one in a
// fixed order answers, Nemotron free -> the free models (OpenRouter free and the others in Settings, Models) -> the
// small model on this computer -> the paid agent. The switch is said once, not on every turn, and a failed one is
// skipped for a while instead of being waited for on every turn.

import type { Talker } from "$lib/stores/voice.svelte";

/** The fallback order. */
export const TALK_ORDER: Talker[] = ["nemotron", "free", "local", "claude"];

/** How long a talker that failed is skipped before it is tried again. */
export const SKIP_MS = 5 * 60_000;

/** After this long, a talker failing again has its switch said again. */
export const SAY_AGAIN_MS = 30 * 60_000;

/** How long one answer may take before the next talker is asked (the warm and local ones speak while writing). */
export const TALK_TIMEOUT_MS = 20_000;

export const TALKER_NAMES: Record<Talker, string> = {
  nemotron: "Nemotron free",
  free: "the free models",
  local: "the model on this computer",
  claude: "Claude Code",
};

/**
 * The talkers to try, in order: the chosen one first (always: its failure says why), then the rest of the order,
 * leaving out what is not set up.
 */
export function talkChain(chosen: Talker, can: Record<Talker, boolean>): Talker[] {
  return [chosen, ...TALK_ORDER.filter((t) => t !== chosen && can[t])];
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

  /** Why `t` last failed (kept for the voice log while it is skipped). */
  why(t: Talker): string {
    return this.#why.get(t) ?? "";
  }

  /** A key or setting changed: every talker is tried again at once. */
  retryAll(): void {
    this.#failed.clear();
  }

  /** Whether `t` is skipped now (it failed within SKIP_MS). The last one in a chain is never skipped. */
  skipped(t: Talker, now = Date.now()): boolean {
    const at = this.#failed.get(t);
    return at !== undefined && now - at < SKIP_MS;
  }

  failed(t: Talker, now = Date.now(), why = ""): void {
    if (why) this.#why.set(t, why);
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
