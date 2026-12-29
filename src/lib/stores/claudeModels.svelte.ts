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

/** How often an open window reads the kept answer again (the machine re-asks Claude Code on its own, hourly). */
export const REREAD_MS = 60 * 60 * 1000;

class ClaudeModelsStore {
  #asks = 0;
  #timer: ReturnType<typeof setInterval> | null = null;

  /** Reads the shown machine's kept answer, then asks it to look again (never blocks the window). */
  async load(): Promise<void> {
    const ask = ++this.#asks;
    const machine = shownMachine();
    const apply = (a: ClaudeModelsAnswer | null) => {
      if (ask !== this.#asks || machine !== shownMachine() || !a) return;
      const models = readModels(a.models);
      claudeModels.current = models.length ? models : null;
    };
    this.#timer ??= setInterval(() => void this.reread(), REREAD_MS);
    apply(await api.agent.claudeModels(false).catch(() => null));
    apply(await api.agent.claudeModels(true).catch(() => null));
  }

  /** The kept answer read again, so a window open for days shows a model that came meanwhile. */
  async reread(): Promise<void> {
    const machine = shownMachine();
    const a = await api.agent.claudeModels(false).catch(() => null);
    if (!a || machine !== shownMachine()) return;
    const models = readModels(a.models);
    if (models.length) claudeModels.current = models;
  }

  /** Another machine is shown: its own Claude Code's models (the built-in list until it answers). */
  switched(): void {
    claudeModels.current = null;
    void this.load();
  }
}

export const claudeModelsStore = new ClaudeModelsStore();
