/**
 * What the agent descriptions read for Claude Code's models: the shown machine's kept answer from its Claude Code
 * (null: none yet, the built-in list is used) and the knowledge release's `claudeModels` rows. Kept apart from the
 * stores so providers.ts can read it without importing them (as ownModels.svelte.ts).
 */
import type { ClaudeModelRow, CurrentClaudeModel } from "./claudeModels";

export const claudeModels = $state<{ current: CurrentClaudeModel[] | null; release: ClaudeModelRow[] }>({
  current: null,
  release: [],
});
