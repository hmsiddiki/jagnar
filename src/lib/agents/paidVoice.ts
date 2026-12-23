/**
 * The voice with a paid agent's models (owner 2026-12-23, PLAN-VOICE-HANDS K). For every paid agent (Claude Code now;
 * Codex, GitHub Copilot, Gemini CLI when added) the same two roles: the `talker`, its cheapest fast model, which talks,
 * looks at the screen and clicks; and the `reviewer`, a balanced strong model of the same agent, which reviews a light
 * talker's actions. Balanced, not the very best: for Claude the reviewer is Opus, not Fable (about double the price).
 *
 * The free talkers (local, Nemotron, Cloudflare, Gemini) are not here and never mixed in: this is the paid side only.
 * The roles come from the knowledge release first (step 38) and the built-in rows second; the user's own picks in
 * Settings, Voice always win, and Jagnar never changes them.
 */
import type { AgentModel } from "./providers";
import { priceWords } from "./claudeModels";

/** One agent's roles. `talker` and `reviewer` are a model id or a family word ("haiku", "opus"). */
export type RoleRow = { agent: string; talker: string; reviewer: string };

/** The roles resolved to the agent's current model ids. */
export type VoiceRoles = { talker: string; reviewer: string };

/** Built in (2026-12-23); a knowledge release corrects these without an app update. */
export const BUILT_IN_ROLES: RoleRow[] = [{ agent: "claude-code", talker: "haiku", reviewer: "opus" }];

/** The shown machine's knowledge release rows, set by the knowledge store when it reads a release. */
export const rolesRelease: { rows: RoleRow[] } = { rows: [] };

/** A model's output price, unknown last. */
const outPrice = (m: AgentModel) => m.price?.[1] ?? Number.POSITIVE_INFINITY;

/** The model `want` names: the exact id, else the first (strongest) one of that family. */
function pick(models: readonly AgentModel[], want: string): AgentModel | undefined {
  const w = want.trim().toLowerCase();
  if (!w) return undefined;
  return (
    models.find((m) => m.id.toLowerCase() === w) ??
    models.find((m) =>
      m.id
        .toLowerCase()
        .split(/[-/:.]/)
        .includes(w),
    )
  );
}

/**
 * The agent's voice roles among its current models (strongest first, as agents list them). Without a row: the
 * cheapest model talks and the strongest reviews. Undefined when the agent offers no models.
 */
export function voiceRolesOf(
  agent: string,
  models: readonly AgentModel[],
  release: readonly RoleRow[] = rolesRelease.rows,
): VoiceRoles | undefined {
  const served = models.filter((m) => m.status !== "retired");
  if (served.length === 0) return undefined;
  const row = release.find((r) => r.agent === agent) ?? BUILT_IN_ROLES.find((r) => r.agent === agent);
  const cheapest = served.map((m, i) => ({ m, i })).sort((a, b) => outPrice(a.m) - outPrice(b.m) || a.i - b.i)[0].m;
  const talker = (row && pick(served, row.talker)) || cheapest;
  const reviewer = (row && pick(served, row.reviewer)) || served[0];
  return { talker: talker.id, reviewer: reviewer.id };
}

/**
 * A paid agent's models as choices for the voice (Settings, Voice, Paid), cheapest first. Every one says paid, with its
 * price when known: none of them is a free talker. Retired ones are left out.
 */
export function paidModelChoices(models: readonly AgentModel[]): { id: string; label: string }[] {
  const sorted = models
    .filter((m) => m.status !== "retired")
    .map((m, i) => ({ m, i }))
    .sort((a, b) => outPrice(a.m) - outPrice(b.m) || a.i - b.i)
    .map(({ m }) => m);
  return sorted.map((m) => ({
    id: m.id,
    label: [m.label, m.price ? `paid, ${priceWords(m.price)}` : "paid", m.older ? "earlier version" : ""]
      .filter(Boolean)
      .join(" · "),
  }));
}
