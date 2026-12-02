<script lang="ts">
  /** "Rewind to before this run" (owner, 2026-12-02): under an ended run, what its return point holds and the one
   * action that puts the project's files and database back. Files changed after the run are named first. */
  import { api, errorText } from "$lib/api";
  import { pointLine, rewindQuestion, type ReturnPointInfo } from "$lib/plan/returnPoint";

  interface Props {
    projectId: string;
    runId: string;
    /** Called after a rewind, so the plan is read again. */
    onrewound?: () => void;
  }
  let { projectId, runId, onrewound }: Props = $props();

  let info = $state<ReturnPointInfo | null>(null);
  let busy = $state(false);
  let asked = $state<string[]>([]);
  let said = $state("");
  let error = $state("");

  async function load() {
    try {
      info = await api.planRun.returnPoint(projectId, runId);
    } catch {
      info = null;
    }
  }

  $effect(() => {
    void projectId;
    void runId;
    asked = [];
    said = "";
    error = "";
    load();
  });

  async function rewind(force: boolean) {
    busy = true;
    error = "";
    try {
      const r = await api.planRun.rewind(projectId, runId, force);
      if (!r.done) {
        asked = r.asked;
        return;
      }
      asked = [];
      said = r.said;
      await load();
      onrewound?.();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  let line = $derived(pointLine(info));
</script>

{#if line}
  <div class="return-point">
    <span class="dim">{line}</span>
    {#if !info?.rewoundAt && !asked.length}
      <button
        type="button"
        disabled={busy}
        onclick={() => rewind(false)}
        title="Puts the project's files (and its database, when saved) back as they were before this run. Files the run added are moved aside, and the database as it is now is kept first, so nothing is lost."
        >{busy ? "Rewinding…" : "Rewind to before this run"}</button
      >
    {/if}
    {#if asked.length}
      <div class="ask">
        <span>{rewindQuestion(asked)}</span>
        <button type="button" class="primary" disabled={busy} onclick={() => rewind(true)}>Rewind anyway</button>
        <button type="button" disabled={busy} onclick={() => (asked = [])}>Cancel</button>
      </div>
    {/if}
    {#if said}<p class="said">{said}</p>{/if}
    {#if error}<p class="error">{error}</p>{/if}
  </div>
{/if}

<style>
  .return-point {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px 10px;
    margin: 6px 0;
    font-size: var(--qx-text-small);
  }
  .ask {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    width: 100%;
  }
  .said,
  .error {
    width: 100%;
    margin: 0;
  }
  .error {
    color: var(--qx-status-failed);
  }
  .dim {
    opacity: 0.75;
  }
</style>
