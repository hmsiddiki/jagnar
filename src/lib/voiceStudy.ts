// PLAN-VOICE-HANDS 24 (owner 2026-12-22): a project the voice found by name is studied before the turn is answered
// again. This PC's core gives a compact, capped bundle (its index slices, memory notes, decisions and plans) and
// compares the stamps of the kept summary's sources in code; a model writes or updates the short summary only when
// something changed. Nothing changed = the kept summary is used at once, with no model call.

import type { Talker } from "$lib/stores/voice.svelte";
import { TALKER_NAMES } from "$lib/voiceFallback";
import { foundLine, type FoundItem } from "$lib/voiceFind";
import { summaryChain } from "$lib/voiceThin";

/** One source a summary was made from, with its stamp (as This PC's core keeps it; passed back unchanged). */
export type StudySource = { kind: string; id: string; name?: string; stamp: string };

/** What This PC's core answers for a study (voice_study). */
export type Study = {
  /** "same": the kept summary holds; "changed": update it from `material` (only what changed); "new": write one. */
  state: "same" | "changed" | "new";
  name: string;
  summary: string;
  material: string;
  changed: string[];
  gone: string[];
  /** The project's index was built now (it had none). */
  built: boolean;
  sources: StudySource[];
  made_at: number;
};

/** The longest summary (This PC's core cuts it to the same size). */
export const STUDY_MAX = 900;
/** A study taking longer than this is said to take a few more moments. */
export const STUDY_SLOW_MS = 3000;
export const STUDY_MOMENTS = "Taking a few more moments to learn more about it.";

/**
 * PLAN-VOICE-HANDS 25 (owner 2026-12-22): the models that may get project details by default: the paid agent, models
 * on this computer, Gemini and Cloudflare. Not Nemotron free (NVIDIA keeps what is said under its trial terms) and not
 * the free models (many free providers log what is sent to them). About me is not limited this way: its short
 * summary already went to every talker before (step 22), so its chain (summaryChain) stays as it is.
 */
export const PROJECT_MODELS_DEFAULT: Talker[] = ["claude", "local", "gemini", "cloudflare"];

/** Every model the user can allow project details to, in the order Settings, Voice shows them. */
export const PROJECT_MODEL_PICKS: Talker[] = ["claude", "local", "gemini", "cloudflare", "nemotron", "free"];

/** The models the user allows project details to (Settings, Voice); nothing saved = the defaults. */
export function projectModelsOf(s: { project_models?: Talker[] } | null | undefined): Talker[] {
  const v = s?.project_models;
  if (!Array.isArray(v)) return PROJECT_MODELS_DEFAULT;
  return PROJECT_MODEL_PICKS.filter((t) => v.includes(t));
}

/**
 * The models that may write a project's summary, in order (quiet, like About me's summary), left to those allowed
 * project details. The one place studies pick models: a study or re-study never goes to a model not allowed.
 */
export function studyChain(
  can: Record<Talker, boolean>,
  allowed: readonly Talker[] = PROJECT_MODELS_DEFAULT,
): Talker[] {
  return summaryChain(can).filter((t) => allowed.includes(t));
}

/**
 * Whether a turn's prompt carries project details: a found project's detail (its folder or studied summary) known in
 * this talk or found just now. Only projects count: plans, tasks, reminders and notes are shown by their names and a
 * short line, as before; the study of a project is what holds the user's work, so that is what is kept back.
 */
export function carriesProject(known: FoundItem[], foundNow: string): boolean {
  return known.some((k) => k.kind === "project" && !!k.detail) || /^project .*\(.+\)$/s.test(foundNow);
}

/** The same items and "found just now" line without any project's detail (names stay: a name tells nothing). */
export function withoutProjectDetail(known: FoundItem[], foundNow: string): { known: FoundItem[]; foundNow: string } {
  const bare = (k: FoundItem): FoundItem => (k.kind === "project" ? { kind: k.kind, id: k.id, name: k.name } : k);
  const hit = known.find((k) => k.kind === "project" && foundLine(k) === foundNow);
  return {
    known: known.map(bare),
    foundNow: hit
      ? foundLine(bare(hit))
      : foundNow.startsWith("project ")
        ? foundNow.replace(/ \(.*\)$/s, "")
        : foundNow,
  };
}

/**
 * The models to try for a turn that carries project details, from the role's chain (its chosen one first): only the
 * allowed ones; when the chosen one is not allowed, the judge comes first (it may get them and decides anyway), then
 * the rest of the chain in its order. Empty: no model allowed project details can answer here.
 */
export function projectOrder(chain: Talker[], judge: Talker, allowed: readonly Talker[]): Talker[] {
  const first = chain[0];
  const order =
    first !== undefined && !allowed.includes(first) && chain.includes(judge)
      ? [judge, ...chain.filter((t) => t !== judge)]
      : chain;
  return order.filter((t) => allowed.includes(t));
}

/** Said once a talk when a turn with project details goes to another model than the one that talks. */
export function projectSay(t: Talker): string {
  return `I'll use ${TALKER_NAMES[t]} for project details.`;
}

/** Said once a talk when no model allowed project details can answer (the turn is answered without them). */
export const PROJECT_NONE_SAY =
  "None of the models allowed to get project details can answer now, so I am answering without them.";

/** Said once a talk when no model allowed project details is set up to study a project. */
export const STUDY_NONE_SAY = "I cannot study projects with the models allowed to get project details.";

/** A study as answered by This PC's core, read with care: anything of another shape is no study (null). */
export function studyOf(v: unknown): Study | null {
  if (!v || typeof v !== "object" || Array.isArray(v)) return null;
  const o = v as Record<string, unknown>;
  if (o.state !== "same" && o.state !== "changed" && o.state !== "new") return null;
  const str = (x: unknown) => (typeof x === "string" ? x : "");
  const strs = (x: unknown) => (Array.isArray(x) ? x.filter((l): l is string => typeof l === "string") : []);
  return {
    state: o.state,
    name: str(o.name),
    summary: str(o.summary),
    material: str(o.material),
    changed: strs(o.changed),
    gone: strs(o.gone),
    built: o.built === true,
    sources: Array.isArray(o.sources) ? (o.sources as StudySource[]) : [],
    made_at: typeof o.made_at === "number" ? o.made_at : 0,
  };
}

export const STUDY_SYSTEM = `You write a short summary of one of the user's projects for their voice assistant, so it can talk with them about it: what the project is, where it stands now, the open plans and steps, what changed lately, and the decisions made. Use only what you are given; never invent. Leave out passwords, keys and other secrets. Plain sentences in English, no list, no heading, no quotes, at most ${STUDY_MAX} characters. Reply with the summary only.`;

/** The prompt for a first study: the whole bundle. */
export function studyPrompt(s: Pick<Study, "name" | "material">): string {
  return `Project: ${s.name}\n\nWhat Jagnar knows about it:\n${s.material}`;
}

/** The prompt for a study again: the old summary and only what changed (or is gone) since it was made. */
export function restudyPrompt(s: Pick<Study, "name" | "summary" | "material">): string {
  return `Project: ${s.name}\n\nThe summary so far:\n${s.summary}\n\n${s.material}\n\nWrite the summary again with these changes (keep what still holds, drop what is gone).`;
}

/** The voice log's line for a study's outcome. */
export function studyLogLine(s: Study, made: boolean): string {
  const built = s.built ? "index built; " : "";
  if (s.state === "same") return `${built}used kept summary (unchanged)`;
  if (!made) return `${built}not studied: no model wrote the summary${s.summary ? " (kept summary used)" : ""}`;
  if (s.state === "new") return `${built}studied fresh`;
  const n = s.changed.length + s.gone.length;
  const what = [...s.changed, ...s.gone.map((g) => `${g} (gone)`)].join(", ");
  return `${built}re-studied ${n} changed source${n === 1 ? "" : "s"}: ${what}`;
}

/** The found project's detail line for the turn: its folder, then the summary. */
export function studiedDetail(folder: string | undefined, summary: string): string {
  const f = (folder ?? "").trim();
  return summary ? (f ? `${f}. ${summary}` : summary) : f;
}
