<script lang="ts">
  /**
   * Runner v2's run screen (docs/RUNNER-V2.md section 10): what the runner is doing now, what it is waiting for (with
   * the blocker), the spend of each step as information only, and the timeline. Everything is read from the core's
   * v2 tables; nothing here keeps a second record. Shown only for a plan the core keeps as a v2 plan; for any other
   * plan file it shows nothing.
   */
  import { api, type Project } from "$lib/api";
  import {
    doingLine,
    groups,
    headline,
    lineText,
    live,
    mergeLines,
    newestId,
    since,
    spendLine,
    spendTotal,
    waitingTitle,
    waitingYours,
    type RunScreen,
    type TimelineLine,
  } from "$lib/plan/runScreen";
  import { inbox } from "$lib/stores/inbox.svelte";
  import JudgedList from "./JudgedList.svelte";
  import { v2Form } from "$lib/plan/v2Card";
  import { openQuestion } from "$lib/stores/questions.svelte";

  /** The open Inbox item of a blocker or plan change the run waits for, answered right here (PLAN-RUNNER-V2 29b). */
  const cardOf = (key: string | null) =>
    key ? (inbox.items.find((i) => i.key === key && i.status === "open" && !!v2Form(i)) ?? null) : null;

  interface Props {
    project: Project;
    file: string;
    /** The window knows a run is at work: keep reading. */
    running?: boolean;
  }

  let { project, file, running = false }: Props = $props();

  let isV2 = $state(false);
  let screen = $state<RunScreen | null>(null);
  let lines = $state<TimelineLine[]>([]);
  let now = $state(Date.now() / 1000);
  let polling = $derived(running || live(screen));
  let shown = $derived(
    isV2 &&
      screen !== null &&
      (screen.run !== null || screen.waiting.length > 0 || lines.length > 0 || (screen.decisions?.length ?? 0) > 0),
  );
  let parts = $derived(groups(lines, screen?.run?.id ?? null));

  async function refresh(fresh: boolean) {
    const key = `${project.id}\n${file}`;
    try {
      const r = await api.planRun.v2Screen(project.id, file);
      if (key !== `${project.id}\n${file}`) return;
      isV2 = r.plan;
      screen = r.screen;
      if (!r.plan || !r.screen) {
        lines = [];
        return;
      }
      const after = fresh ? 0 : newestId(lines);
      if (fresh || r.screen.lastEvent > after) {
        const page = await api.planRun.v2Timeline(project.id, file, after);
        if (key !== `${project.id}\n${file}`) return;
        lines = fresh ? page.lines : mergeLines(lines, page.lines);
      }
      now = Date.now() / 1000;
    } catch {
      isV2 = false;
      screen = null;
    }
  }

  /** The decision whose "take back" waits for the owner's yes, and what the last take-back said. */
  let asking = $state<number | null>(null);
  let forgetSaid = $state("");

  async function forget(id: number) {
    asking = null;
    try {
      const r = await api.planRun.v2Forget(project.id, file, id);
      forgetSaid = `Taken back: ${r.takenBack}. The runner asks again next time.`;
    } catch (e) {
      forgetSaid = String(e);
    }
    await refresh(false);
  }

  $effect(() => {
    void project.id;
    void file;
    lines = [];
    void refresh(true);
  });

  $effect(() => {
    if (!polling) return;
    const t = setInterval(() => void refresh(false), 3000);
    return () => clearInterval(t);
  });
</script>

{#if shown && screen}
  <div class="run-screen">
    <div class="head">
      <strong>Run screen</strong>
      <span class="hint">{headline(screen, now)}</span>
    </div>

    <section>
      <h4>Doing now</h4>
      {#if screen.doing.length}
        {#each screen.doing as d (d.step)}
          <p class="row">
            {doingLine(d)}{#if d.since}<span class="hint"> · at work for {since(d.since, now)}</span>{/if}
          </p>
        {/each}
      {:else}
        <p class="hint">{live(screen) ? "Between steps." : "Nothing: no run is at work."}</p>
      {/if}
    </section>

    <section>
      <h4>Waiting for</h4>
      {#if screen.waiting.length}
        {#each screen.waiting as w, i (i)}
          <div class="wait {w.kind}">
            <div><strong>{waitingTitle(w)}</strong>: {w.text}</div>
            {#if waitingYours(w)}<div class="hint">{waitingYours(w)}</div>{/if}
            {#if w.inbox && cardOf(w.inbox)}
              <!-- Answered in the question bubble over the plan view, not in this card. -->
              <button type="button" class="answer" onclick={() => openQuestion(w.inbox!)}>Answer it</button>
            {/if}
          </div>
        {/each}
      {:else}
        <p class="hint">Nothing.</p>
      {/if}
    </section>

    <!-- While the run works; after it, the end report lists them. -->
    {#if polling && screen.judged?.length}
      <JudgedList {project} {file} items={screen.judged} onChanged={() => void refresh(false)} />
    {/if}

    {#if screen.decisions?.length}
      <section>
        <h4>Your remembered decisions</h4>
        <p class="hint">The runner follows these without asking; take one back and it asks again.</p>
        {#each screen.decisions as d (d.id)}
          <div class="decision" class:no={d.saidNo}>
            <div>
              {d.text}{#if d.otherPlan}<span class="hint"> · given in another plan</span>{/if}
            </div>
            {#if d.words}<div class="hint">Your words: "{d.words}"</div>{/if}
            {#if asking === d.id}
              <span class="hint">Take this back?</span>
              <button type="button" class="answer" onclick={() => void forget(d.id)}>Yes, take it back</button>
              <button type="button" class="plain" onclick={() => (asking = null)}>No</button>
            {:else}
              <button type="button" class="plain" onclick={() => (asking = d.id)}>Take back</button>
            {/if}
          </div>
        {/each}
        {#if forgetSaid}<p class="hint">{forgetSaid}</p>{/if}
      </section>
    {/if}

    {#if screen.spend.length}
      <section>
        <h4>Spend</h4>
        <p class="hint">{spendTotal(screen)}</p>
        {#each screen.spend as p (p.step)}
          <p class="row small">{spendLine(p)}</p>
        {/each}
      </section>
    {/if}

    {#if lines.length}
      <section>
        <h4>Timeline</h4>
        {#each parts as g, i (`${g.runId}-${g.lines[0].id}`)}
          <details open={i === parts.length - 1}>
            <summary>{g.title}</summary>
            <ol class="timeline">
              {#each g.lines as l (l.id)}
                <li class="actor-{l.actor}">{lineText(l)}</li>
              {/each}
            </ol>
          </details>
        {/each}
      </section>
    {/if}
  </div>
{/if}

<style>
  .run-screen {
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
  .wait {
    padding: var(--qx-space-2) 0;
    border-top: 1px solid var(--qx-border);
  }
  .answer {
    margin-top: var(--qx-space-1);
    padding: 3px 10px;
    border: 1px solid var(--qx-accent);
    border-radius: 6px;
    background: var(--qx-accent);
    color: #fff;
    font: inherit;
    cursor: pointer;
  }
  .decision {
    padding: var(--qx-space-2) 0;
    border-top: 1px solid var(--qx-border);
  }
  .decision.no > div:first-child {
    color: var(--qx-text-secondary);
  }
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
  .timeline {
    margin: var(--qx-space-2) 0 0;
    padding: 0;
    list-style: none;
    font-family: var(--qx-font-mono, monospace);
    font-size: var(--qx-text-small);
    white-space: pre-wrap;
  }
  .timeline li.actor-owner {
    color: var(--qx-accent);
  }
  .timeline li.actor-agent,
  .timeline li.actor-doctor {
    color: var(--qx-text-secondary);
  }
</style>
