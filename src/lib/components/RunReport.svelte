<script lang="ts">
  /**
   * Runner v2's end report (docs/RUNNER-V2.md section 10, "The end report"): evidence per step, steps set aside, what
   * is not proved, known failures, findings, decisions, what only a person can check, cost and time, and the merge
   * risk with how it is judged. Then the owner's end choice (apply the copy, open a PR, keep), which the core writes
   * into the run's timeline. Shown only for a v2 plan with a run; for any other plan file it shows nothing.
   */
  import { api, errorText, type Project } from "$lib/api";
  import {
    changedText,
    checkText,
    chosenText,
    itemText,
    lists,
    reportHeadline,
    riskTitle,
    stepCost,
    type Choice,
    type RunReport,
  } from "$lib/plan/runReport";

  interface Props {
    project: Project;
    file: string;
    /** The window knows a run is at work: the report waits for its end. */
    running?: boolean;
  }

  let { project, file, running = false }: Props = $props();

  let report = $state<RunReport | null>(null);
  let busy = $state(false);
  let error = $state("");

  async function load() {
    const key = `${project.id}\n${file}`;
    try {
      const r = await api.planRun.v2Report(project.id, file);
      if (key !== `${project.id}\n${file}`) return;
      report = r.plan ? r.report : null;
    } catch {
      report = null;
    }
  }

  $effect(() => {
    void project.id;
    void file;
    void running;
    error = "";
    void load();
  });

  async function choose(c: Choice) {
    if (busy || !report) return;
    busy = true;
    error = "";
    try {
      await api.planRun.v2End(project.id, file, c.id, report.run.id);
      await load();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = false;
    }
  }
</script>

{#if report && report.ended && !running}
  <div class="run-report">
    <div class="head">
      <strong>End report</strong>
      <span class="hint">{reportHeadline(report)}</span>
    </div>
    {#if report.message}<p class="hint">{report.message}</p>{/if}

    <section class="risk {report.risk.level}">
      <h4>{riskTitle(report.risk)}</h4>
      <ul>
        {#each report.risk.reasons as reason, i (i)}<li>{reason}</li>{/each}
      </ul>
      <p class="hint">{changedText(report.changed)}</p>
      <details>
        <summary class="hint">How this is judged</summary>
        <p class="hint">{report.risk.how}</p>
      </details>
    </section>

    <section>
      <h4>Steps</h4>
      {#each report.steps as s (s.step)}
        <details open={s.doneHere}>
          <summary>
            Step {s.step} · {s.title}: {s.status.replace(/_/g, " ")}{#if s.usd || s.secs}<span class="hint">
                · {stepCost(s)}</span
              >{/if}
          </summary>
          {#if s.evidence.length}
            <ul class="small">
              {#each s.evidence as e, i (i)}<li>{e}</li>{/each}
            </ul>
          {/if}
          {#each s.checks as c, i (i)}
            <p class="row small check {c.result}">{checkText(c)}</p>
          {/each}
        </details>
      {/each}
      {#each report.planChecks as c, i (i)}
        <p class="row small check {c.result}">The plan: {checkText(c)}</p>
      {/each}
    </section>

    {#each lists(report) as part (part.title)}
      {#if part.items.length}
        <section>
          <h4>{part.title}</h4>
          {#each part.items as i, n (n)}<p class="row small">{itemText(i)}</p>{/each}
        </section>
      {/if}
    {/each}

    <section>
      <h4>Before the run</h4>
      <p class="hint">{report.cleanStart}</p>
      {#each report.known as k, i (i)}<p class="row small">{k}</p>{/each}
    </section>

    <section>
      <h4>What now</h4>
      {#if report.end.chosen}<p class="row">{chosenText(report.end.chosen)}</p>{/if}
      {#each report.end.choices as c (c.id)}
        <div class="choice">
          <button type="button" disabled={busy} onclick={() => choose(c)}>{c.label}</button>
          <span class="hint">{c.text}</span>
        </div>
      {/each}
      <p class="hint">{report.end.git}</p>
      {#if error}<p class="error">{error}</p>{/if}
    </section>
  </div>
{/if}

<style>
  .run-report {
    margin-top: var(--qx-space-3);
    padding: var(--qx-space-3);
    border: 1px solid color-mix(in srgb, var(--qx-accent) 40%, var(--qx-border));
    border-radius: var(--qx-radius-card);
  }
  .head {
    display: flex;
    gap: var(--qx-space-2);
    align-items: baseline;
  }
  h4 {
    margin: var(--qx-space-3) 0 var(--qx-space-1);
  }
  ul {
    margin: var(--qx-space-1) 0;
    padding-left: var(--qx-space-4);
  }
  .row {
    margin: var(--qx-space-1) 0;
  }
  .small {
    font-size: var(--qx-text-small);
  }
  .hint {
    margin: var(--qx-space-1) 0;
    color: var(--qx-text-secondary);
    font-size: var(--qx-text-small);
  }
  .check.failed,
  .risk.high h4 {
    color: var(--qx-danger);
  }
  .risk.medium h4 {
    color: var(--qx-warning);
  }
  .choice {
    display: flex;
    gap: var(--qx-space-2);
    align-items: baseline;
    margin: var(--qx-space-2) 0;
  }
  .error {
    color: var(--qx-danger);
  }
</style>
