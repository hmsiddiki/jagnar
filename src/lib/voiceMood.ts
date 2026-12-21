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

/** Said with every personality, Plain too: safety does not depend on a style (docs/PLAN-MOOD.md M2). */
export const CARE =
  "If the user says anything about hurting themselves, wanting to die, or being in danger: answer with care and warmth, encourage them to reach someone they trust or their local emergency number or crisis line now, and offer to help contact someone only if they say yes; never contact anyone by yourself.";

/** How a mood word from the helper is put to the model (M2). */
const MOODS: Record<string, string> = {
  happy: "happy",
  laughing: "laughing",
  sad: "sad",
  angry: "angry or upset",
  crying: "crying",
  low: "low on energy, maybe tired (not sure)",
};

/** The line for the mood the voice heard in this talk; nothing for none or an unknown word. */
export function moodLine(mood: unknown): string {
  const desc = typeof mood === "string" ? MOODS[mood] : undefined;
  if (!desc) return "";
  return `How their voice sounded just now (from its sound, not their words): ${desc}. It only shapes your tone, quietly: never say how their voice sounds and never name a mood (not "you sound happy"). It is often wrong: their words always win, and angry, rude or upset words mean they are not happy, whatever it says. At most once in a talk, and only when their words agree, you may be glad with them or ask one short, gentle question when they seem sad or tired.\n`;
}

/** The lines put at the top of a turn's prompt. Plain: only the care rule (the voice as it was before M1 otherwise). */
export function personalityLines(p: string | undefined, userName: string, awayMs: number | null): string {
  const kind: Personality = p === "calm" || p === "plain" ? p : "warm";
  if (kind === "plain") return `${CARE}\n`;
  const lines = [kind === "warm" ? WARM : CALM, CARE];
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
