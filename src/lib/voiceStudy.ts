// PLAN-VOICE-HANDS 24 (owner 2026-12-22): a project the voice found by name is studied before the turn is answered
// again. This PC's core gives a compact, capped bundle (its index slices, memory notes, decisions and plans) and
// compares the stamps of the kept summary's sources in code; a model writes or updates the short summary only when
// something changed. Nothing changed = the kept summary is used at once, with no model call.

import type { Talker } from "$lib/stores/voice.svelte";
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
 * The models that may write a project's summary, in order (quiet, like About me's summary). One place on purpose:
 * PLAN-VOICE-HANDS 25 narrows it to the models the user allows to get project details.
 */
export function studyChain(can: Record<Talker, boolean>): Talker[] {
  return summaryChain(can);
}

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
