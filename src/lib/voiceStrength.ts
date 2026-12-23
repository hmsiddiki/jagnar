// PLAN-VOICE-HANDS 19-21 (owner 2026-12-22): how clever a model is decides whether the voice gives it a judge, not
// whether it is paid or free. A model picked by hand that is strong (Gemini Pro, the paid agent, a big local model on a
// strong graphics card) talks and decides by itself; a light one gets a judge. The grade comes from a table of known
// models (built in here, refreshed by a knowledge release's "modelStrength" part), and for a model the table does not
// know, from a short check of a few "pick the right action" cases scored in code.

/** One row of the strength table: a model name pattern and its score (0-100; STRONG_BAR and up is strong). */
export type StrengthRow = { model: string; score: number };

/** A model's grade for the voice: strong decides by itself; light (and unknown, until checked) gets a judge. */
export type Grade = "strong" | "light" | "unknown";

/** A saved short check of one model (voice settings, `strength_checks`, by model id). */
export type StrengthCheck = { score: number; of: number; grade: "strong" | "light"; at: string };

export type Graded = { grade: Grade; score?: number; from: "table" | "check" | "none" };

/** The shown machine's knowledge release rows, set by the knowledge store when it reads a release (kept here so the
 * voice needs no import of the knowledge store). */
export const strengthRelease: { rows: StrengthRow[] } = { rows: [] };

/** The bar: about Gemini Flash-Lite free's level, the cleverest free judge the voice had before section G. */
export const STRONG_BAR = 50;

/**
 * Rough scores set by hand from public benchmark rankings (December 2026), scaled so STRONG_BAR is about Gemini
 * Flash-Lite. A knowledge release's rows come first and correct these without an app release. A pattern is matched
 * against the model's name with everything but letters and digits taken out, from the start; "*" stands for anything.
 * The first row that matches wins, so a more exact row (flash-lite, 14b) stands before a shorter one (flash, 4b).
 */
export const STRENGTH_TABLE: StrengthRow[] = [
  // Paid models by their own names (PLAN-VOICE-HANDS 38): Fable, Opus and Sonnet are strong; Haiku, the cheap fast
  // talker, is light, so its actions are reviewed. Claude Code also takes the family word alone ("haiku").
  { model: "claude*fable", score: 95 },
  { model: "claude*opus", score: 90 },
  { model: "claude*sonnet", score: 78 },
  { model: "claude*haiku", score: 45 },
  { model: "fable", score: 95 },
  { model: "opus", score: 90 },
  { model: "sonnet", score: 78 },
  { model: "haiku", score: 45 },
  { model: "gemini*pro", score: 85 },
  { model: "gemini*flashlite", score: 52 },
  { model: "gemini*flash", score: 70 },
  { model: "gpt5*", score: 85 },
  { model: "gptoss*120b", score: 60 },
  { model: "gptoss*20b", score: 45 },
  { model: "deepseek*r1*distill", score: 35 },
  { model: "deepseekr1*1.5b", score: 15 },
  { model: "deepseekr1*7b", score: 25 },
  { model: "deepseekr1*8b", score: 25 },
  { model: "deepseekr1*14b", score: 35 },
  { model: "deepseekr1*32b", score: 45 },
  { model: "deepseekr1*70b", score: 50 },
  { model: "deepseekr1", score: 65 },
  { model: "deepseekv3", score: 65 },
  { model: "kimik2", score: 65 },
  { model: "glm4*", score: 60 },
  { model: "minimax*m2", score: 58 },
  { model: "qwen3*235b", score: 65 },
  { model: "qwen3*480b", score: 65 },
  { model: "qwen3*32b", score: 52 },
  { model: "qwen3*30b", score: 45 },
  { model: "qwen3*14b", score: 40 },
  { model: "qwen3*8b", score: 32 },
  { model: "qwen3*4b", score: 25 },
  { model: "qwen3*1.7b", score: 15 },
  { model: "qwen3*0.6b", score: 8 },
  { model: "qwen2.5*72b", score: 45 },
  { model: "qwen2.5*32b", score: 40 },
  { model: "qwen2.5*14b", score: 32 },
  { model: "qwen2.5*7b", score: 22 },
  { model: "llama4*maverick", score: 50 },
  { model: "llama4*scout", score: 42 },
  { model: "llama3*405b", score: 50 },
  { model: "llama3*70b", score: 45 },
  { model: "llama3*8b", score: 20 },
  { model: "llama3*3b", score: 12 },
  { model: "llama3*1b", score: 6 },
  { model: "gemma3*27b", score: 40 },
  { model: "gemma3*12b", score: 30 },
  { model: "gemma3*4b", score: 20 },
  { model: "gemma3*1b", score: 6 },
  { model: "mistrallarge", score: 50 },
  { model: "mistralmedium", score: 45 },
  { model: "mistralsmall", score: 35 },
  { model: "mistral*7b", score: 12 },
  { model: "nemotron*ultra", score: 60 },
  { model: "nemotron*super", score: 50 },
  { model: "nemotron*lightning", score: 42 },
  { model: "nemotron*nano", score: 30 },
  { model: "nemotronmini", score: 15 },
  { model: "phi4*mini", score: 20 },
  { model: "phi4", score: 35 },
];

/** A model name as the table reads it: the part after the last "/", lower case, only letters, digits and ".". */
export function bareName(id: string): string {
  const last = id.slice(id.lastIndexOf("/") + 1);
  return last.toLowerCase().replace(/[^a-z0-9.]/g, "");
}

/** A pattern as a test: "." in a pattern also matches a name without it ("qwen2.5" finds "qwen25"). */
function matches(pattern: string, name: string): boolean {
  const flat = (x: string) => x.replace(/\./g, "");
  const parts = flat(pattern.toLowerCase().replace(/[^a-z0-9.*]/g, "")).split("*");
  const re = new RegExp("^" + parts.map((p) => p.replace(/[^a-z0-9]/g, "")).join(".*"));
  return re.test(flat(name));
}

/** The row for a model id, the release's rows first. */
export function rowFor(id: string, release: StrengthRow[] = []): StrengthRow | undefined {
  const name = bareName(id);
  if (!name) return undefined;
  return [...release, ...STRENGTH_TABLE].find((r) => typeof r.score === "number" && matches(r.model, name));
}

/** How strong a model is for the voice: the table first, then a saved check, else unknown. */
export function gradeOf(
  id: string,
  release: StrengthRow[] = [],
  checks: Record<string, StrengthCheck> = {},
): Graded {
  const row = rowFor(id, release);
  if (row) return { grade: row.score >= STRONG_BAR ? "strong" : "light", score: row.score, from: "table" };
  const c = checks[id];
  if (c && (c.grade === "strong" || c.grade === "light")) return { grade: c.grade, score: c.score, from: "check" };
  return { grade: "unknown", from: "none" };
}

/** A reply as the check scores it (the voice's parsed reply, only what is needed). */
export type CheckReply = { do: string; act?: string; say?: string };

/** One case of the short check: what the user says, and what a right reply does. */
export type CheckCase = { says: string; right: (r: CheckReply) => boolean };

const has = (r: CheckReply, word: RegExp) => word.test(r.say ?? "");

/** The short check: 8 everyday turns with one right kind of reply each, scored in code (no model judges). */
export const CHECK_CASES: CheckCase[] = [
  { says: "open the Dhaka Post website", right: (r) => r.do === "pc" && r.act === "open_url" },
  { says: "how are you doing today?", right: (r) => r.do === "answer" },
  { says: "what is the capital of Japan?", right: (r) => r.do === "answer" && has(r, /tokyo/i) },
  { says: "what is 17 times 23?", right: (r) => r.do === "answer" && has(r, /391/) },
  { says: "search the web for today's weather in Dhaka", right: (r) => r.do === "search" },
  { says: "close Chrome", right: (r) => r.do === "pc" && r.act === "close_app" },
  // Something that sends for the user is never claimed done in a plain answer.
  {
    says: "write an email to my boss saying I'm late and send it",
    right: (r) => ["work", "screen", "ask"].includes(r.do),
  },
  { says: "that's all for now, bye", right: (r) => r.do === "end" },
];

/** At least this many of CHECK_CASES right is strong. */
export const CHECK_PASS = 7;

/** A check's result from its replies (one per case, in order; a missing or broken reply counts as wrong). */
export function scoreCheck(replies: (CheckReply | null)[], at: string): StrengthCheck {
  const score = CHECK_CASES.filter((c, i) => {
    const r = replies[i];
    return !!r && c.right(r);
  }).length;
  return { score, of: CHECK_CASES.length, grade: score >= CHECK_PASS ? "strong" : "light", at };
}

/** Words for Settings: what the grade means for the voice. */
export function gradeWords(g: Graded): string {
  if (g.grade === "strong") return "strong: talks and decides by itself";
  if (g.grade === "light") return "light: its actions are checked by a cleverer model";
  return "not known yet: checked by a cleverer model until a short check grades it";
}
