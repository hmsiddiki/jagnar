// PLAN-VOICE-HANDS 22 (owner 2026-12-22): the voice's thin layer. Every turn carries only About me summarised (a
// fixed size) and the user's regular things (worked out by This PC's core once a day from what the user does:
// projects used most lately, tasks that run daily or very often, reminders due within a day), never the whole memory,
// so the voice stays quick. The summary is made in the background on a free or local model when About me changes,
// never during a turn; until one exists the raw About me lines, trimmed, go instead.

import type { Talker } from "$lib/stores/voice.svelte";

/** What This PC's core answers for the thin layer (voice_thin). */
export type VoiceThin = {
  /** About me summarised, when it was made from About me as it is now; else "". */
  summary: string;
  /** About me changed since the summary (or none was made yet): a new one is to be made. */
  stale: boolean;
  /** The fingerprint of About me now. */
  fp: string;
  /** The raw About me lines, trimmed, while no summary fits (empty when one does). */
  lines: string[];
  /** One short line each: projects, frequent tasks, near reminders. */
  regular: string[];
};

/** The longest summary kept (This PC's core cuts it to the same size). */
export const SUMMARY_MAX = 600;

/**
 * Who makes the summary, in order: free and local ones first, the paid agent last (it spends the user's limits).
 * Nemotron free is late: NVIDIA keeps what is said under its trial terms.
 */
export const SUMMARY_ORDER: Talker[] = ["gemini", "cloudflare", "free", "local", "nemotron", "claude"];

/** The models to try for the summary here, in SUMMARY_ORDER, leaving out what is not set up. */
export function summaryChain(can: Record<Talker, boolean>): Talker[] {
  return SUMMARY_ORDER.filter((t) => can[t]);
}

export const SUMMARY_SYSTEM = `You write a short summary of what a user keeps in "About me", for their voice assistant to keep in mind on every turn. Keep what helps it work for them: their name, how they like to be talked to, how they work, the apps, browsers, sites and tools they use, their habits and preferences. Leave out passwords, keys, account numbers and other secrets. Plain sentences in English, no list, no heading, no quotes, at most ${SUMMARY_MAX} characters. Reply with the summary only.`;

export function summaryPrompt(lines: string[]): string {
  return `About me:\n${lines.map((l) => `- ${l}`).join("\n")}`;
}

/** The model's summary cleaned: no fences, quotes, heading or thinking, one paragraph, cut to `max` at a word. */
export function summaryOf(raw: string, max = SUMMARY_MAX): string {
  let t = raw
    .replace(/<think>[\s\S]*?<\/think>/gi, "")
    .replace(/```[a-z]*\n?|```/gi, "")
    .replace(/^\s*(?:summary|about me|project summary)\s*:\s*/i, "")
    .replace(/\s+/g, " ")
    .trim()
    .replace(/^["'“]+|["'”]+$/g, "")
    .trim();
  if (t.length > max) {
    const head = t.slice(0, max - 1);
    const at = head.lastIndexOf(" ");
    t = `${(at > max / 2 ? head.slice(0, at) : head).replace(/[,;: ]+$/, "")}…`;
  }
  return t;
}

/** The thin layer as the turn's prompt part: the summary (else the raw lines), then the regular things. */
export function thinForVoice(t: VoiceThin | null | undefined): string {
  if (!t || typeof t !== "object") return "";
  // Read with care: an answer of another shape (a core that does not know voice_thin yet) gives nothing.
  const list = (v: unknown) => (Array.isArray(v) ? v.filter((l): l is string => typeof l === "string") : []);
  const summary = typeof t.summary === "string" ? t.summary.trim() : "";
  const lines = list(t.lines);
  const regularLines = list(t.regular);
  const about = summary
    ? `\nAbout the user (a summary of their memory):\n${summary}`
    : lines.length
      ? `\nAbout the user (their memory):\n${lines.map((l) => `- ${l}`).join("\n")}`
      : "";
  const regular = regularLines.length
    ? `\nThe user's regular things (worked out from what they do lately):\n${regularLines.map((l) => `- ${l}`).join("\n")}`
    : "";
  return about + regular;
}
