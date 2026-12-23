/**
 * Jagnar's knowledge releases (O1-K): made in their own workspace, signed, and taken by every machine by itself with
 * the app update check. The machine checks the signature and every part; the window shows the shown machine's
 * release. Each part is `{checkedOn?, items}`; parts that need a newer Jagnar are left out by the machine.
 */
import { parseGuides, type FreeProvider, type Guide, type LocalModel } from "./guides";
import type { StrengthRow } from "$lib/voiceStrength";
import type { ClaudeModelRow } from "./claudeModels";
import type { RoleRow } from "./paidVoice";

/** A note on one model (or every model whose id starts with `model` without its last `*`). */
export interface ModelNote {
  model: string;
  /** What it is good at. */
  good?: string;
  /** Whether its tool calls are reliable ("" when not known). */
  tools?: "reliable" | "unreliable" | "";
  /** Known problems. */
  problems?: string;
}

interface Part<T> {
  checkedOn?: string;
  items: T[];
}

export interface KnowledgeRelease {
  version: number;
  published: string;
  note: string;
  parts: {
    guides?: Part<unknown>;
    freeProviders?: Part<FreeProvider>;
    localModels?: Part<LocalModel>;
    modelNotes?: Part<ModelNote>;
    /** PLAN-VOICE-HANDS 19: rows that correct the voice's built-in model strength table. */
    modelStrength?: Part<StrengthRow>;
    responses?: Part<{ id: string; say: string }>;
    /** Claude models with their prices and whether they are still served (before the built-in table). */
    claudeModels?: Part<ClaudeModelRow>;
    /** PLAN-VOICE-HANDS 38: each paid agent's voice roles (its cheapest fast talker, its balanced reviewer). */
    paidRoles?: Part<RoleRow>;
  };
  /** Parts that need a newer Jagnar. */
  skipped: string[];
}

export interface KnowledgeState {
  release: KnowledgeRelease | null;
  /** Seconds since 1970; 0 when it never looked. */
  checkedAt: number;
  error: string;
}

/** The release's guides that pass the window's guide check (a broken one leaves the built-in guides). */
export function releaseGuides(r: KnowledgeRelease | null): Guide[] {
  const items = r?.parts.guides?.items;
  if (!items?.length) return [];
  const g = parseGuides({ guides: items });
  return typeof g === "string" ? [] : g;
}

/** The note for a model id ("ollama/qwen3-coder:30b"), by its whole id or the part after its provider. */
export function noteFor(notes: ModelNote[], id: string): ModelNote | undefined {
  const bare = id.includes("/") ? id.slice(id.indexOf("/") + 1) : id;
  const hits = (m: string, x: string) => (m.endsWith("*") ? x.startsWith(m.slice(0, -1)) : x === m);
  return notes.find((n) => hits(n.model, id) || hits(n.model, bare));
}

/** What a model note says in a few words, for a label ("" when nothing). */
export function noteLine(n: ModelNote | undefined): string {
  if (!n) return "";
  const tools =
    n.tools === "unreliable" ? "tool calls often break" : n.tools === "reliable" ? "reliable tool calls" : "";
  return [n.good, tools, n.problems].filter(Boolean).join(" · ");
}

/** What the release brings, in a line ("3 free providers, 2 model notes"). */
export function releaseSummary(r: KnowledgeRelease): string {
  const n = (k: keyof KnowledgeRelease["parts"]) => r.parts[k]?.items.length ?? 0;
  const say = (c: number, one: string, many: string) => (c === 0 ? "" : c === 1 ? `1 ${one}` : `${c} ${many}`);
  return [
    say(n("guides"), "setup guide", "setup guides"),
    say(n("freeProviders"), "free provider", "free providers"),
    say(n("localModels"), "local model", "local models"),
    say(n("modelNotes"), "model note", "model notes"),
    say(n("modelStrength"), "model strength", "model strengths"),
    say(n("responses"), "smart response", "smart responses"),
    say(n("claudeModels"), "Claude model", "Claude models"),
    say(n("paidRoles"), "paid agent's voice roles", "paid agents' voice roles"),
  ]
    .filter(Boolean)
    .join(", ");
}
