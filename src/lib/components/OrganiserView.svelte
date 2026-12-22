<script lang="ts">
  // The Organiser page: Today, Reminders and Tasks as tabs in the work area, not parts of the settings
  // (PLAN-VOICE-HANDS 28, owner 2026-12-22). A Notes tab comes later.
  import { ui, type OrganiserTab } from "$lib/stores/ui.svelte";
  import TasksView from "./TasksView.svelte";
  import Settings from "@lucide/svelte/icons/settings";

  const TABS: { id: OrganiserTab; label: string }[] = [
    { id: "today", label: "Today" },
    { id: "reminders", label: "Reminders" },
    { id: "tasks", label: "Tasks" },
  ];
</script>

<section class="organiser" aria-label="Organiser">
  <header>
    <h2>Organiser</h2>
    <div class="tabs" role="tablist">
      {#each TABS as t (t.id)}
        <button
          type="button"
          role="tab"
          class:active={ui.organiserTab === t.id}
          aria-selected={ui.organiserTab === t.id}
          onclick={() => (ui.organiserTab = t.id)}>{t.label}</button
        >
      {/each}
    </div>
    <span class="spacer"></span>
    <button type="button" class="settings" onclick={() => ui.openSettings("organiser")}>
      <Settings size={13} /> Settings
    </button>
  </header>
  <div class="body">
    {#if ui.organiserTab === "today"}
      <p class="muted">Today's overview comes next.</p>
    {:else}
      <TasksView mode={ui.organiserTab} />
    {/if}
  </div>
</section>

<style>
  .organiser {
    display: flex;
    flex-direction: column;
    height: 100%;
    min-height: 0;
  }

  header {
    display: flex;
    align-items: center;
    gap: 14px;
    padding: 8px 16px 0;
    border-bottom: 1px solid var(--qx-border);
  }

  h2 {
    margin: 0;
    font-size: 15px;
  }

  .tabs {
    display: flex;
    gap: 2px;
  }

  .tabs button {
    padding: 6px 12px;
    border: 0;
    border-bottom: 2px solid transparent;
    background: none;
    color: var(--qx-text-secondary);
    font: inherit;
    cursor: pointer;
  }

  .tabs button.active {
    color: var(--qx-text);
    border-bottom-color: var(--qx-accent);
  }

  .spacer {
    flex: 1;
  }

  .settings {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    padding: 4px 8px;
    border: 0;
    background: none;
    color: var(--qx-text-secondary);
    font: inherit;
    cursor: pointer;
  }

  .body {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    padding: 0 16px 24px;
  }

  .muted {
    color: var(--qx-text-secondary);
  }
</style>
