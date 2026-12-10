<script lang="ts">
  /** "Rewind to before this run" (owner, 2026-12-02): under an ended run, what its return point holds and the one
   * action that puts the project's files and database back. Files changed after the run are named first. A run that
   * worked on a copy also shows where its work is, with "Apply anyway" / "Throw the copy away" while it is kept. */
  import { api, errorText } from "$lib/api";
  import { copyLine, pointLine, rewindQuestion, type ReturnPointInfo } from "$lib/plan/returnPoint";

  interface Props {
    projectId: string;
    runId: string;
    /** The run's copy, when it worked on one. */
    copyId?: string;
    /** Called after a rewind or an apply, so the plan is read again. */
    onrewound?: () => void;
  }
  let { projectId, runId, copyId = "", onrewound }: Props = $props();

  let info = $state<ReturnPointInfo | null>(null);
  let copy = $state<{ copy: string; status: string; said: string; url: string } | null>(null);
  let busy = $state(false);
  let asked = $state<string[]>([]);
  let said = $state("");
  let error = $state("");

  async function load() {
    // The props are read before the first wait: a resumed run replaces this one and this point goes away meanwhile,
    // and reading a prop after that warns (derived_inert, Windows b8 2026-12-10).
    const [p, r, c] = [projectId, runId, copyId];
    try {
      info = await api.planRun.returnPoint(p, r);
    } catch {
      info = null;
    }
    try {
      copy = c ? await api.planRun.copy(p, c) : null;
    } catch {
      copy = null;
    }
  }

  $effect(() => {
    void projectId;
    void runId;
    void copyId;
    asked = [];
    said = "";
    error = "";
    load();
  });

  async function act(what: () => Promise<void>) {
    busy = true;
    error = "";
    try {
      await what();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }

  const rewind = (force: boolean) =>
    act(async () => {
      const r = await api.planRun.rewind(projectId, runId, force);
      if (!r.done) {
        asked = r.asked;
        return;
      }
      asked = [];
      said = r.said;
      await load();
      onrewound?.();
    });

  const applyCopy = () =>
    act(async () => {
      said = await api.planRun.copyApply(projectId, copyId, runId);
      await load();
      onrewound?.();
    });

  const throwCopy = () =>
    act(async () => {
      said = await api.planRun.copyThrow(projectId, copyId);
      await load();
    });

  let line = $derived(pointLine(info));
  let copied = $derived(copyLine(copy));
</script>

{#if line || copied}
  <div class="return-point">
    {#if copied}
      <div class="ask">
        <span class="dim">{copied}</span>
        {#if copy?.status === "kept"}
          <button type="button" disabled={busy} onclick={applyCopy}>Apply anyway</button>
          <button type="button" disabled={busy} onclick={throwCopy}>Throw the copy away</button>
        {/if}
      </div>
    {/if}
    {#if line}
      <span class="dim">{line}</span>
      {#if !info?.rewoundAt && !asked.length}
        <button
          type="button"
          disabled={busy}
          onclick={() => rewind(false)}
          title="Puts the project's files (and its database, when saved) back as they were before this run. Files the run added are moved aside, and the database as it is now is kept first, so nothing is lost."
          >{busy ? "Working…" : "Rewind to before this run"}</button
        >
      {/if}
    {/if}
    {#if asked.length}
      <div class="ask">
        <span>{rewindQuestion(asked)}</span>
        <button type="button" class="primary" disabled={busy} onclick={() => rewind(true)}>Rewind anyway</button>
        <button type="button" disabled={busy} onclick={() => (asked = [])}>Cancel</button>
      </div>
    {/if}
    {#if said && said !== copied}<p class="said">{said}</p>{/if}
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
