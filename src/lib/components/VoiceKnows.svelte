<script lang="ts">
  /**
   * What the voice knows every turn (PLAN-VOICE-HANDS 22, owner 2026-12-22): About me summarised and the user's
   * regular things, read-only. Shown beside About me (Memory) and in Settings, Voice. Showing it also makes the
   * summary again when About me changed (in the background, never during a turn). `watch`: shown again when it
   * changes (Memory's entries).
   */
  import { voice } from "$lib/stores/voice.svelte";
  import type { VoiceThin } from "$lib/voiceThin";

  let { watch = null }: { watch?: unknown } = $props();

  let thin = $state<VoiceThin | null>(null);

  async function load() {
    thin = await voice.thin(true);
    if (thin?.stale && (await voice.summarise())) thin = await voice.thin();
  }

  $effect(() => {
    void watch;
    void load();
  });
</script>

<div class="knows">
  <strong>What the voice knows every turn</strong>
  <span class="muted small"
    >Kept short so the voice stays quick, never your whole memory; worked out by Jagnar on this computer, read-only.</span
  >
  <div class="part">
    <span class="muted small">About me, summarised:</span>
    {#if thin?.summary}
      <p>{thin.summary}</p>
    {:else if thin?.lines.length}
      <p class="muted">
        {voice.summarising ? "Being summarised now." : "Not summarised yet; it is tried again after your next talk."} Until
        then the voice gets the first {thin.lines.length} About me entries as they are.
      </p>
    {:else}
      <p class="muted">Nothing in About me yet.</p>
    {/if}
  </div>
  <div class="part">
    <span class="muted small">Your regular things (worked out once a day from what you do):</span>
    {#if thin?.regular.length}
      <ul>
        {#each thin.regular as line (line)}<li>{line}</li>{/each}
      </ul>
    {:else}
      <p class="muted">
        Nothing regular yet: the projects you use most, tasks that run every day and reminders due within a day show
        here.
      </p>
    {/if}
  </div>
</div>

<style>
  .knows {
    display: flex;
    flex-direction: column;
    gap: 6px;
    padding: 8px 0;
  }

  .part p,
  .part ul {
    margin: 2px 0 0;
  }

  .part ul {
    padding-left: 18px;
  }

  .muted {
    color: var(--qx-text-secondary);
  }

  .small {
    font-size: 0.9em;
  }
</style>
