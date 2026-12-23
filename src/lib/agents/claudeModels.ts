/**
 * Claude Code's models without a Jagnar update for each new one (owner 2026-12-23). The installed Claude Code names
 * its current models (the machine asks it, see src-tauri/src/claude_models.rs); earlier versions of each family ("More
 * models"), prices and whether a model is still served come from the knowledge release's `claudeModels` part first
 * and the built-in table below second. Without an answer from Claude Code the built-in current ids are used.
 */
import type { AgentModel } from "./providers";

export type ModelStatus = "served" | "retiring" | "retired";

/** One known Claude model, as the knowledge release and the built-in table list it. */
export interface ClaudeModelRow {
  id: string;
  label: string;
  family: string;
  /** US dollars per million tokens, [input, output]. */
  price: [number, number];
  status?: ModelStatus;
  /** The day a retiring model goes (YYYY-MM-DD). */
  retires?: string;
}

/** One model the installed Claude Code offers now (the machine's kept answer). */
export interface CurrentClaudeModel {
  /** Claude Code's own name for it ("opus"). */
  value: string;
  /** The full id ("claude-opus-5-6"). */
  id: string;
  label: string;
  family: string;
  efforts?: string[];
}

/** The families strongest first; a family added later comes after these. */
export const CLAUDE_FAMILIES = ["fable", "opus", "sonnet", "haiku"];

/** The current model of each family when Claude Code cannot be asked (as FALLBACK_CURRENT in claude_models.rs). */
export const FALLBACK_CURRENT_IDS = ["claude-fable-5-2", "claude-opus-5-6", "claude-sonnet-5-6", "claude-haiku-5-5"];

/**
 * The built-in table (all served on 2026-12-23; the same as BUILT_IN in src-tauri/src/claude_models.rs). A knowledge
 * release corrects it without an app update; the publish check warns when Claude Code knows a newer model than this.
 */
export const BUILT_IN_CLAUDE: ClaudeModelRow[] = [
  { id: "claude-fable-5-2", label: "Fable 5.2", family: "fable", price: [8, 40] },
  { id: "claude-fable-5-1", label: "Fable 5.1", family: "fable", price: [10, 50] },
  { id: "claude-fable-5", label: "Fable 5", family: "fable", price: [10, 50] },
  { id: "claude-opus-5-6", label: "Opus 5.6", family: "opus", price: [4, 20] },
  { id: "claude-opus-5-5", label: "Opus 5.5", family: "opus", price: [4, 20] },
  { id: "claude-opus-5", label: "Opus 5", family: "opus", price: [5, 25] },
  { id: "claude-sonnet-5-6", label: "Sonnet 5.6", family: "sonnet", price: [2, 10] },
  { id: "claude-sonnet-5-5", label: "Sonnet 5.5", family: "sonnet", price: [2, 10] },
  { id: "claude-sonnet-5", label: "Sonnet 5", family: "sonnet", price: [2, 10] },
  { id: "claude-haiku-5-5", label: "Haiku 5.5", family: "haiku", price: [0.1, 0.5] },
  { id: "claude-haiku-4-5", label: "Haiku 4.5", family: "haiku", price: [1, 5] },
];

/** How many earlier versions of a family "More models" shows. */
export const MORE_PER_FAMILY = 2;

/** "claude-opus-5-6" -> "opus" ("" for an id not shaped like that). */
export function familyOf(id: string): string {
  const m = /^claude-([a-z]+)(?:-|$)/.exec(id);
  return m ? m[1] : "";
}

/** "claude-opus-5-6" -> [5, 6]; a date at the end ("claude-haiku-4-5-20251001") is not a version. */
export function versionOf(id: string): number[] {
  const out: number[] = [];
  for (const p of id.split("-").slice(2)) {
    if (!/^\d{1,7}$/.test(p)) break;
    out.push(Number(p));
  }
  return out;
}

/** Whether model `a` is a newer version than `b` (missing parts count as 0). */
export function isNewer(a: string, b: string): boolean {
  const [x, y] = [versionOf(a), versionOf(b)];
  for (let i = 0; i < Math.max(x.length, y.length); i++) {
    const [p, q] = [x[i] ?? 0, y[i] ?? 0];
    if (p !== q) return p > q;
  }
  return false;
}

/** A model's name from its id: "claude-opus-5-6" -> "Opus 5.6", "claude-haiku-4-5-20251001" -> "Haiku 4.5". */
export function nameFromId(id: string): string {
  const family = familyOf(id);
  if (!family) return id;
  const name = family[0].toUpperCase() + family.slice(1);
  const version = versionOf(id);
  return version.length ? `${name} ${version.join(".")}` : name;
}

/**
 * Whether a text names the model rather than describes it: it starts with the family ("Opus 5.6" for an opus id).
 * Claude Code 2.1.329 sends only "For complex work and everyday tasks", and that was shown as the name (owner
 * 2026-12-23, Windows).
 */
export function namesModel(text: string, id: string): boolean {
  const t = text.trim().toLowerCase();
  const family = familyOf(id);
  return !!family && t.length <= 40 && t.startsWith(family);
}

/**
 * The name for a model: the description's text before " · " ("Opus 5.6 · For complex work" -> "Opus 5.6"), else the
 * display name, else one made from the id; a text that does not name the model is skipped.
 */
export function labelOf(description: string, display: string, id: string): string {
  const head = (description.split(" · ")[0] ?? "").trim();
  if (namesModel(head, id)) return head;
  if (namesModel(display, id)) return display.trim();
  return nameFromId(id);
}

/**
 * The models in a list from the machine (its kept answer) or straight from Claude Code's `initialize` answer
 * (`response.response.models`): "default" left out, each id once, unknown shapes skipped.
 */
export function readModels(list: unknown): CurrentClaudeModel[] {
  const out: CurrentClaudeModel[] = [];
  for (const raw of Array.isArray(list) ? list : []) {
    const m = (raw ?? {}) as Record<string, unknown>;
    const str = (k: string) => (typeof m[k] === "string" ? (m[k] as string).trim() : "");
    const value = str("value");
    if (!value || value === "default") continue;
    const id = str("id") || str("resolvedModel") || (value.startsWith("claude-") ? value : "");
    const family = familyOf(id);
    if (!family || out.some((o) => o.id === id)) continue;
    const efforts = Array.isArray(m.efforts)
      ? m.efforts
      : Array.isArray(m.supportedEffortLevels)
        ? m.supportedEffortLevels
        : [];
    out.push({
      value,
      id,
      // A kept answer from before the name check may hold a description as its name.
      label: namesModel(str("label"), id) ? str("label") : labelOf(str("description"), str("displayName"), id),
      family,
      efforts: efforts.filter((e): e is string => typeof e === "string"),
    });
  }
  return out;
}

/** The table: the knowledge release's rows first, then the built-in ones it does not name. */
export function mergeRows(release: readonly ClaudeModelRow[] | undefined): ClaudeModelRow[] {
  const out = [...(release ?? [])];
  for (const r of BUILT_IN_CLAUDE) if (!out.some((o) => o.id === r.id)) out.push(r);
  return out;
}

/** Whether a row is no longer served on `today`: marked retired, or retiring with its day passed. */
export function isRetired(r: ClaudeModelRow, today: string): boolean {
  return r.status === "retired" || (r.status === "retiring" && !!r.retires && r.retires <= today);
}

/**
 * A model's price: its row (knowledge release, then built-in), else its family's newest known price (a brand-new model
 * with no row yet), else none.
 */
export function priceOf(id: string, rows: readonly ClaudeModelRow[]): [number, number] | undefined {
  const own = rows.find((r) => r.id === id);
  if (own) return own.price;
  const family = familyOf(id);
  const kin = rows.filter((r) => (r.family || familyOf(r.id)) === family && r.price);
  const newest = kin.reduce<ClaudeModelRow | undefined>((t, r) => (!t || isNewer(r.id, t.id) ? r : t), undefined);
  return newest?.price;
}

const rank = (family: string) => {
  const i = CLAUDE_FAMILIES.indexOf(family);
  return i < 0 ? CLAUDE_FAMILIES.length : i;
};

/**
 * The current models, strongest family first, with prices: Claude Code's answer, else the built-in current ids. One
 * a family, its newest: Claude Code 2.1.329 also lists older ones by full id (Opus 5, 4.8, 4.7, 4.6), and they filled
 * the list; earlier versions belong in "More models".
 */
export function currentModels(
  current: readonly CurrentClaudeModel[] | null | undefined,
  rows: readonly ClaudeModelRow[],
): AgentModel[] {
  const list: { id: string; label: string; family: string }[] = current?.length
    ? [...current]
    : FALLBACK_CURRENT_IDS.map((id) => ({
        id,
        label: rows.find((r) => r.id === id)?.label ?? id,
        family: familyOf(id),
      }));
  return list
    .filter((m) => !list.some((o) => o !== m && o.family === m.family && isNewer(o.id, m.id)))
    .filter((m, i, all) => all.findIndex((o) => o.family === m.family) === i)
    .map((m, i) => ({ m, i }))
    .sort((a, b) => rank(a.m.family) - rank(b.m.family) || a.i - b.i)
    .map(({ m }) => {
      const price = priceOf(m.id, rows);
      return price ? { id: m.id, label: m.label, price } : { id: m.id, label: m.label };
    });
}

/**
 * "More models": for each family among the current ones, the versions just older than its current one (up to
 * MORE_PER_FAMILY, newest first), retired ones left out. Each is marked `older` so pickers show them as a group.
 */
export function moreModels(
  current: readonly AgentModel[],
  rows: readonly ClaudeModelRow[],
  today: string,
): AgentModel[] {
  const out: AgentModel[] = [];
  for (const c of current) {
    const family = familyOf(c.id);
    if (!family || current.some((o) => o !== c && familyOf(o.id) === family && isNewer(o.id, c.id))) continue;
    rows
      .filter(
        (r) =>
          (r.family || familyOf(r.id)) === family &&
          r.id !== c.id &&
          isNewer(c.id, r.id) &&
          !isRetired(r, today) &&
          !current.some((o) => o.id === r.id),
      )
      .sort((a, b) => (isNewer(a.id, b.id) ? -1 : isNewer(b.id, a.id) ? 1 : 0))
      .slice(0, MORE_PER_FAMILY)
      .forEach((r) =>
        out.push({
          id: r.id,
          label: r.label,
          price: r.price,
          older: true,
          status: r.status ?? "served",
          ...(r.retires ? { retires: r.retires } : {}),
        }),
      );
  }
  return out;
}

/** A price in a few characters for a picker ("$4 / $20 per M"). */
export function priceWords(price: [number, number] | undefined): string {
  if (!price) return "";
  const n = (x: number) => `$${Number(x.toFixed(2))}`;
  return `${n(price[0])} / ${n(price[1])} per M`;
}

/** A model's status in a few words ("" while it is simply served). */
export function statusWords(m: Pick<AgentModel, "status" | "retires">): string {
  if (m.status === "retiring") return m.retires ? `retires ${m.retires}` : "retiring soon";
  if (m.status === "retired") return "retired";
  return "";
}

/** Today as YYYY-MM-DD (UTC), as the machine compares retiring days. */
export function today(now = new Date()): string {
  return now.toISOString().slice(0, 10);
}

/** The Claude models as the voice's paid choices (the generic list in paidVoice.ts: every row paid, with its price). */
export { paidModelChoices as claudeTalkChoices } from "./paidVoice";
