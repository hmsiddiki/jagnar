<script lang="ts">
  /**
   * Runner v2's end report (docs/RUNNER-V2.md section 10, "The end report"): evidence per step, steps set aside, what
   * is not proved, known failures, findings, decisions, what only a person can check, cost and time, and the merge
   * risk with how it is judged. Then the owner's end choice (apply the copy, open a PR, keep), which the core writes
   * into the run's timeline, and the retro after the run (core `plan/v2/retro.rs`): asked once per run when the
   * report first shows an ended run, with the small model reading the timeline (what the code proves is kept even
   * when no model answers). Shown only for a v2 plan with a run; for any other plan file it shows nothing.
   */
  import { api, errorText, type Project } from "$lib/api";
  import { planner } from "$lib/stores/planner.svelte";
  import JudgedList from "./JudgedList.svelte";
  import {
    changedText,
    checkText,
    chosenText,
    endedText,
    glance,
    itemText,
    judgeLine,
    lists,
    retroHeadline,
    retroRows,
    riskTitle,
    stepCost,
    stepMeter,
    type Choice,
    type RunReport,
  } from "$lib/plan/runReport";
  import { meterLine } from "$lib/plan/runScreen";

  interface Props {
    project: Project;
    file: string;
    /** The window knows a run is at work: the report waits for its end. */
    running?: boolean;
    /** The agent and the small model that read the run's timeline for the retro. */
    agentId: string;
    model: string;
  }

  let { project, file, running = false, agentId, model }: Props = $props();

  let report = $state<RunReport | null>(null);
  let busy = $state(false);
  let error = $state("");
  let retroBusy = $state(false);
  /** The runs whose retro was asked from this window (once per run). */
  const retroAsked = new Set<string>();

  /** The retro of an ended run that has none yet: the core says what to ask, the small model reads the timeline. */
  async function retro(r: RunReport) {
    const key = `${project.id}\n${file}\n${r.run.id}`;
    if (!r.ended || r.retro || retroAsked.has(key)) return;
    retroAsked.add(key);
    retroBusy = true;
    try {
      const { prompt } = await api.planRun.v2RetroPrompt(project.id, file, r.run.id);
      if (prompt === null) return;
      let answer: string | null = null;
      let by = `${agentId} ${model}`;
      try {
        answer = (
          await planner.ask(project, prompt, model, "After the run: the retro", { agentId, lean: true, quiet: true })
        ).text;
      } catch (e) {
        by = `no model: ${errorText(e)}`;
      }
      await api.planRun.v2Retro(project.id, file, answer, by, r.run.id);
      await load();
    } catch (e) {
      error = errorText(e);
    } finally {
      retroBusy = false;
    }
  }

  async function load() {
    const key = `${project.id}\n${file}`;
    try {
      const r = await api.planRun.v2Report(project.id, file);
      if (key !== `${project.id}\n${file}`) return;
      report = r.plan ? r.report : null;
      if (report && !running) void retro(report);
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
      <span class="hint">{endedText(report)}</span>
    </div>
    <!-- A glance first: done, waiting, what is yours, cost. Every detail is folded below. -->
    <ul class="glance">
      {#each glance(report) as g (g.kind)}<li class={g.kind}>{g.text}</li>{/each}
    </ul>
    {#if report.message}<p class="hint">{report.message}</p>{/if}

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

    <h4>Details</h4>

    <details class="part risk {report.risk.level}">
      <summary>{riskTitle(report.risk)}</summary>
      <ul>
        {#each report.risk.reasons as reason, i (i)}<li>{reason}</li>{/each}
      </ul>
      <p class="hint">{changedText(report.changed)}</p>
      <details>
        <summary class="hint">How this is judged</summary>
        <p class="hint">{report.risk.how}</p>
      </details>
    </details>

    <details class="part">
      <summary>Steps ({report.steps.length})</summary>
      {#if meterLine(report.meter)}<p class="hint">Run meter: {meterLine(report.meter)}</p>{/if}
      {#each report.steps as s (s.step)}
        <details class="step">
          <summary>
            Step {s.step} · {s.title}: {s.status.replace(/_/g, " ")}{#if s.usd || s.secs}<span class="hint">
                · {stepCost(s)}</span
              >{/if}
          </summary>
          {#if meterLine(stepMeter(report, s.step))}
            <p class="row small hint">{meterLine(stepMeter(report, s.step))}</p>
          {/if}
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
      {#if judgeLine(report.judge)}<p class="row small">{judgeLine(report.judge)}</p>{/if}
    </details>

    {#if report.judged?.length}
      <details class="part">
        <summary>Settled by the judge ({report.judged.length})</summary>
        <JudgedList {project} {file} items={report.judged} onChanged={() => void load()} />
      </details>
    {/if}

    {#each lists(report) as part (part.title)}
      {#if part.items.length}
        <details class="part">
          <summary>{part.title} ({part.items.length})</summary>
          {#each part.items as i, n (n)}<p class="row small">{itemText(i)}</p>{/each}
        </details>
      {/if}
    {/each}

    <details class="part">
      <summary
        >Retro{#if report.retro}<span class="hint"> · {retroHeadline(report.retro)}</span>{/if}</summary
      >
      {#if report.retro}
        {#each retroRows(report.retro) as row (row.key)}<p class="row small">{row.text}</p>{/each}
        {#if report.retro.notTaken.length}
          <details>
            <summary class="hint">Suggested and not taken</summary>
            {#each report.retro.notTaken as t, i (i)}<p class="row small">{t}</p>{/each}
          </details>
        {/if}
        <p class="hint">Read by: {report.retro.readBy}</p>
      {:else if retroBusy}
        <p class="hint">Reading the run's timeline for what would have saved work…</p>
      {/if}
    </details>

    <details class="part">
      <summary>Before the run</summary>
      <p class="hint">{report.cleanStart}</p>
      {#each report.known as k, i (i)}<p class="row small">{k}</p>{/each}
    </details>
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
  .glance {
    margin: var(--qx-space-2) 0;
    padding: 0;
    list-style: none;
  }
  .glance li {
    margin: 2px 0;
  }
  .glance li.yours {
    font-weight: 600;
  }
  .part {
    margin: var(--qx-space-1) 0;
  }
  .part > summary {
    cursor: pointer;
  }
  .step {
    margin-left: var(--qx-space-3);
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
  .risk.high > summary {
    color: var(--qx-danger);
  }
  .risk.medium > summary {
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
