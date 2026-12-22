/**
 * Finding a project, plan, task, reminder or memory note by name (PLAN-VOICE-HANDS 23, owner 2026-12-22). The voice
 * replies {"do":"find","name":"...","kind":"..."}; This PC's core matches the name in code by how it sounds
 * (voice_find.rs, no model). One clear match is found and the turn is answered again with it; names that sound alike
 * are asked about ("Jagnar or Jagner?"), never guessed; nothing found is said plainly. The user's answers are learned
 * (heard form -> meant item, in the voice settings' `found_names`) so asking grows rare.
 */

export const FIND_KINDS = ["project", "plan", "task", "reminder", "note"] as const;
export type FindKind = (typeof FIND_KINDS)[number];

/** One thing found in Jagnar's own lists. Steps 24 (studying a project) and 26 (acting on it) start from kind + id. */
export type FoundItem = {
  kind: FindKind;
  id: string;
  name: string;
  detail?: string;
  /** A studied project's folder and kept summary apart (PLAN-VOICE-HANDS 26: a plan hand-off gives them to the
   * worker only when it may get project details). */
  folder?: string;
  summary?: string;
};

/** What This PC's core answers for a lookup (voice_find). */
export type FindResult = {
  result: "found" | "ask" | "none";
  items: FoundItem[];
  /** The heard form as kept for learning (lower case, filler words left out). */
  key: string;
  /** Picked by an answer the user gave before. */
  learned: boolean;
  /** A learned item that no longer exists: its pair is forgotten. */
  gone: boolean;
};

/** A heard form the user answered once, and what they meant. */
export type FoundName = { heard: string; kind: FindKind; id: string; name: string };

/** How many answers are kept (newest first). */
export const FOUND_NAMES_KEPT = 30;

/** The `pending.target` of a "which one did you mean" question. */
export const FIND_ASK = "find";

/** Words that say what kind of thing is meant, not which one (the same list as voice_find.rs). */
const FILLER = new Set([
  "the",
  "a",
  "an",
  "my",
  "our",
  "of",
  "for",
  "about",
  "called",
  "named",
  "in",
  "project",
  "projects",
  "plan",
  "task",
  "reminder",
  "note",
  "notes",
  "memory",
  "md",
]);

/** A heard name as the core keeps it for learning ("The Jagnar project" is "jagnar"). */
export function findKey(name: string): string {
  const all = name
    .toLowerCase()
    .split(/[^\p{L}\p{N}]+/u)
    .filter(Boolean);
  const kept = all.filter((w) => !FILLER.has(w));
  return (kept.length ? kept : all).join(" ");
}

/** The core's answer read with care: anything of another shape (an older core) is nothing found. */
export function findResultOf(v: unknown, name: string): FindResult {
  const o = (v ?? {}) as Partial<FindResult>;
  const items = Array.isArray(o.items)
    ? o.items.filter(
        (i): i is FoundItem =>
          !!i && typeof i.id === "string" && typeof i.name === "string" && FIND_KINDS.includes(i.kind),
      )
    : [];
  const result = o.result === "found" || o.result === "ask" ? o.result : "none";
  return {
    result: items.length ? result : "none",
    items,
    key: typeof o.key === "string" && o.key ? o.key : findKey(name),
    learned: o.learned === true,
    gone: o.gone === true,
  };
}

/** The choices as said: the name alone, or with its kind when two share a name ("the project Jagnar"). */
export function choiceLabels(items: FoundItem[]): string[] {
  return items.map((i) =>
    items.filter((o) => o.name.toLowerCase() === i.name.toLowerCase()).length > 1 ? `the ${i.kind} ${i.name}` : i.name,
  );
}

/** "Jagnar or Jagner?", "Jagnar, Jagner or Jagnar mobile?" */
export function findQuestion(labels: string[]): string {
  if (labels.length < 2) return `Did you mean ${labels[0] ?? "that"}?`;
  return `${labels.slice(0, -1).join(", ")} or ${labels.at(-1)}?`;
}

/** Which of the choices an answer means: its label (or the item's name), else the one choice it names; none = ask again. */
export function pickedItem(answer: string, labels: string[], items: FoundItem[]): FoundItem | null {
  const a = answer.trim().toLowerCase();
  const exact = items.findIndex((it, i) => labels[i]?.toLowerCase() === a || it.name.toLowerCase() === a);
  if (exact >= 0) return items[exact];
  // Their own words ("the mobile one" against Jagnar / Jagnar mobile): the one choice with the most of its own words
  // (words not in every choice) in the answer; with none of those, the one choice whose words are all in it; else unclear.
  const words = new Set(findKey(a).split(" "));
  const keys = items.map((it) => findKey(it.name).split(" "));
  const scores = keys.map((ws) => ws.filter((w) => words.has(w) && !keys.every((k) => k.includes(w))).length);
  const best = Math.max(0, ...scores);
  if (best > 0) return scores.filter((s) => s === best).length === 1 ? items[scores.indexOf(best)] : null;
  const whole = keys.map((ws) => ws.every((w) => words.has(w)));
  return whole.filter(Boolean).length === 1 ? items[whole.indexOf(true)] : null;
}

/** A found item as a short line for the voice's prompt. */
export function foundLine(i: FoundItem): string {
  return `${i.kind} ${i.name}${i.detail ? ` (${i.detail})` : ""}`;
}

/** The answers with a new one first: one per heard form, FOUND_NAMES_KEPT at most. */
export function withFoundName(list: FoundName[] | undefined, pair: FoundName): FoundName[] {
  const key = findKey(pair.heard);
  return [pair, ...(list ?? []).filter((p) => findKey(p.heard) !== key)].slice(0, FOUND_NAMES_KEPT);
}

/** What was found earlier in this talk, for the following turns' prompts (one short line each). */
export function knownForVoice(known: FoundItem[], foundNow: string): string {
  const lines = known.map(foundLine).filter((l) => !foundNow.includes(l));
  return lines.length
    ? `\nKnown in this talk (found in Jagnar's lists earlier; never find these again; one with nothing in brackets is known by its name only: never describe it or guess what it is from its name, say you have not looked into it yet):\n${lines.map((l) => `- ${l}`).join("\n")}`
    : "";
}

/**
 * PLAN-VOICE-HANDS 27: why the judge should take a turn in which the user named one of their projects, tasks or
 * reminders word for word (voice_named, matched in This PC's core) that was neither looked up this turn nor known in
 * this talk; "" when nothing was missed. Anything not shaped like a found item is passed over.
 */
export function unlookedOf(named: unknown, known: FoundItem[], foundNow: string): string {
  const items = (Array.isArray(named) ? named : []).filter(
    (i): i is FoundItem =>
      !!i &&
      typeof i === "object" &&
      typeof (i as FoundItem).id === "string" &&
      typeof (i as FoundItem).name === "string",
  );
  const missed = items.filter(
    (i) => !known.some((k) => k.kind === i.kind && k.id === i.id) && !foundNow.includes(`${i.kind} ${i.name}`),
  );
  if (!missed.length) return "";
  const names = missed.map((i) => `${i.name} (${i.kind})`).join(", ");
  return `the user named ${names} and it was not looked up: reply with "find" for it, or answer only if it plainly is not what they mean`;
}
