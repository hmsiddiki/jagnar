<script lang="ts">
  /**
   * "Decided by the judge" (PLAN-RUNNER-V2 step 52): every question the plan's judge settled alone in the run, with
   * why and what it rested on (evidence, the owner's memory, Jagnar's knowledge, the plan). The owner may overturn any
   * of them with their own words: the core keeps it as the owner's final word, and a step at work hears it at once.
   * Used by the run screen while a run works and by the end report after it.
   */
  import { api, errorText, type Project } from "$lib/api";
  import { judgedText, judgedWhy, type Judged } from "$lib/plan/runReport";

  interface Props {
    project: Project;
    file: string;
    items: Judged[];
    /** Read the list again after an overturn. */
    onChanged?: () => void;
  }

  let { project, file, items, onChanged }: Props = $props();

  /** The entry whose overturn box is open, what the owner types there, and what the last overturn said. */
  let open = $state<number | null>(null);
  let words = $state("");
  let busy = $state(false);
  let said = $state("");

  async function overturn(entry: number) {
    if (busy || !words.trim()) return;
    busy = true;
    said = "";
    try {
      const r = await api.planRun.v2Overturn(project.id, file, entry, words.trim());
      said = r.told
        ? "Your answer went to the step at work now. It is your final word."
        : "Kept as your final word: the judge and the step's next session go by it.";
      open = null;
      words = "";
      onChanged?.();
    } catch (e) {
      said = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

{#if items.length}
  <section class="judged">
    <h4>Decided by the judge</h4>
    <p class="hint">The plan's judge settled these without asking you. Overturn any of them with your own answer.</p>
    {#each items as j (j.entry)}
      <div class="item" class:overturned={!!j.overturned}>
        <div class="small">{judgedText(j)}</div>
        {#if judgedWhy(j)}<div class="hint">{judgedWhy(j)}</div>{/if}
        {#if j.overturned}
          <div class="hint">You overturned it: "{j.overturned}"</div>
        {/if}
        {#if open === j.entry}
          <div class="box">
            <input
              type="text"
              placeholder="Your answer instead"
              bind:value={words}
              disabled={busy}
              onkeydown={(e) => e.key === "Enter" && void overturn(j.entry)}
            />
            <button type="button" class="answer" disabled={busy || !words.trim()} onclick={() => void overturn(j.entry)}
              >Give my answer</button
            >
            <button type="button" class="plain" disabled={busy} onclick={() => (open = null)}>Cancel</button>
          </div>
        {:else}
          <button
            type="button"
            class="plain"
            onclick={() => {
              open = j.entry;
              words = "";
            }}>{j.overturned ? "Change my answer" : "Overturn"}</button
          >
        {/if}
      </div>
    {/each}
    {#if said}<p class="hint">{said}</p>{/if}
  </section>
{/if}

<style>
  h4 {
    margin: var(--qx-space-3) 0 var(--qx-space-1);
  }
  .item {
    margin: var(--qx-space-2) 0;
  }
  .item.overturned .small {
    text-decoration: line-through;
    color: var(--qx-text-secondary);
  }
  .small {
    font-size: var(--qx-text-small);
  }
  .hint {
    margin: var(--qx-space-1) 0;
    color: var(--qx-text-secondary);
    font-size: var(--qx-text-small);
  }
  .box {
    display: flex;
    gap: var(--qx-space-2);
    align-items: center;
    margin: var(--qx-space-1) 0;
  }
  .box input {
    flex: 1;
  }
  .answer,
  .plain {
    margin-top: var(--qx-space-1);
    padding: 3px 10px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }
  .answer {
    border-color: var(--qx-accent);
    background: var(--qx-accent);
    color: #fff;
  }
</style>
