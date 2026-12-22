<script lang="ts">
  /**
   * The Organiser's quick add line: a reminder in a few words and a time, in the project the filter picked
   * (PLAN-VOICE-HANDS 29, owner 2026-12-22). The full form stays on the Reminders tab.
   */
  import Plus from "@lucide/svelte/icons/plus";
  import { ui } from "$lib/stores/ui.svelte";
  import { projects } from "$lib/stores/projects.svelte";
  import { tasks, localInput } from "$lib/stores/tasks.svelte";
  import { inAnHour, projectOfFilter, quickReminder } from "$lib/organiser";

  let words = $state("");
  let at = $state(localInput(inAnHour(Date.now())));
  let error = $state("");
  let busy = $state(false);

  const project = $derived.by(() => {
    const id = projectOfFilter(ui.organiserProject);
    const p = id ? projects.list.find((x) => x.id === id) : null;
    return p ? projects.shownName(p) : "";
  });

  async function add(): Promise<void> {
    if (busy) return;
    const task = quickReminder(words, at, ui.organiserProject);
    if (typeof task === "string") {
      error = task;
      return;
    }
    busy = true;
    const done = await tasks.add(task);
    busy = false;
    if (!done) {
      error = tasks.error || "It could not be added.";
      return;
    }
    error = "";
    words = "";
    at = localInput(inAnHour(Date.now()));
  }
</script>

<form
  class="quick"
  onsubmit={(e) => {
    e.preventDefault();
    void add();
  }}
>
  <input
    class="words"
    bind:value={words}
    placeholder={project ? `Remind me about… (with ${project})` : "Remind me about…"}
    maxlength="2000"
    aria-label="New reminder"
  />
  <input type="datetime-local" bind:value={at} aria-label="When" />
  <button type="submit" class="btn primary" disabled={busy || !words.trim()}><Plus size={13} /> Add</button>
</form>
{#if error}<p class="error">{error}</p>{/if}

<style>
  .quick {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin: var(--qx-space-3) 0 var(--qx-space-2);
  }

  input {
    min-width: 0;
    height: 28px;
    padding: 0 8px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: var(--qx-bg-window);
    color: var(--qx-text);
    font: inherit;
    user-select: text;
  }

  input:focus {
    outline: none;
    border-color: var(--qx-accent);
  }

  .words {
    flex: 1 1 240px;
  }

  .btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 28px;
    padding: 0 10px;
    border: 1px solid var(--qx-accent);
    border-radius: var(--qx-radius-button);
    background: var(--qx-accent);
    color: #fff;
    font: inherit;
    cursor: pointer;
  }

  .btn:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .error {
    margin: 0 0 var(--qx-space-2);
    color: var(--qx-status-failed);
  }
</style>
