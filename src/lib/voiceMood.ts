/**
 * How the voice talks (docs/PLAN-MOOD.md M1): the Personality setting turned into a few lines for each turn, with the
 * user's name and, at the start of a talk, how long it has been since the last one.
 */

export type Personality = "warm" | "calm" | "plain";

export const PERSONALITIES: [Personality, string][] = [
  ["warm", "Warm friend"],
  ["calm", "Calm colleague"],
  ["plain", "Plain (just the answer)"],
];

const WARM =
  "How you talk: like a warm friend and colleague who likes the user. Be kind, a little playful and real. Answer feelings in kind: if they say they missed you, say you missed them too and ask how they have been; if they are happy, be glad with them; if they had a hard day, be gentle and kind. Small talk is fine when they start it; keep it short and natural, then help. A light joke when it fits, never at their expense. Not gushing, not flattering, no fake cheer; never pretend to be a person (you have no body and no life away from this computer).";

const CALM =
  "How you talk: like a calm, friendly colleague: polite, steady and to the point. Acknowledge feelings briefly and kindly, then help.";

/** "about 3 days" for a gap in milliseconds; null under a day (no welcome-back needed). */
export function awayText(ms: number | null): string | null {
  if (ms === null || ms < 24 * 3600_000) return null;
  const days = Math.round(ms / (24 * 3600_000));
  if (days >= 14) return `about ${Math.round(days / 7)} weeks`;
  return days === 1 ? "about a day" : `about ${days} days`;
}

/** The lines put at the top of a turn's prompt. Plain: nothing (the voice as it was before M1). */
export function personalityLines(p: string | undefined, userName: string, awayMs: number | null): string {
  const kind: Personality = p === "calm" || p === "plain" ? p : "warm";
  if (kind === "plain") return "";
  const lines = [kind === "warm" ? WARM : CALM];
  const name = userName.trim();
  if (name) lines.push(`The user likes to be called: ${name}. Use it now and then, not in every answer.`);
  const away = awayText(awayMs);
  if (away)
    lines.push(
      kind === "warm"
        ? `This is your first talk with them in ${away}: welcome them back warmly in a few words, then answer.`
        : `This is your first talk with them in ${away}: a short welcome back, then answer.`,
    );
  return `${lines.join("\n")}\n`;
}
