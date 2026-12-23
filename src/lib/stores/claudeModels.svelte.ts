/**
 * Claude Code's current models on the shown machine: its kept answer is read at once (the picker shows it straight
 * away), then the machine is asked to look again, which asks Claude Code only when its version changed since. No
 * tokens are spent. Without an answer (no Claude Code, an older one, a machine from before this) the built-in list is
 * used (claudeModels.ts).
 */
import { shownMachine } from "$lib/remote";
import { api, type ClaudeModelsAnswer } from "$lib/api";
import { readModels } from "$lib/agents/claudeModels";
import { claudeModels } from "$lib/agents/claudeModelsState.svelte";

class ClaudeModelsStore {
  #asks = 0;

  /** Reads the shown machine's kept answer, then asks it to look again (never blocks the window). */
  async load(): Promise<void> {
    const ask = ++this.#asks;
    const machine = shownMachine();
    const apply = (a: ClaudeModelsAnswer | null) => {
      if (ask !== this.#asks || machine !== shownMachine() || !a) return;
      const models = readModels(a.models);
      claudeModels.current = models.length ? models : null;
    };
    apply(await api.agent.claudeModels(false).catch(() => null));
    apply(await api.agent.claudeModels(true).catch(() => null));
  }

  /** Another machine is shown: its own Claude Code's models (the built-in list until it answers). */
  switched(): void {
    claudeModels.current = null;
    void this.load();
  }
}

export const claudeModelsStore = new ClaudeModelsStore();
