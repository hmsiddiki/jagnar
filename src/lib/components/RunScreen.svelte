<script lang="ts">
  /**
   * Runner v2's run screen (docs/RUNNER-V2.md section 10): what the runner is doing now, what it is waiting for (with
   * the blocker), the spend of each step as information only, and the timeline. Everything is read from the core's
   * v2 tables; nothing here keeps a second record. Shown only for a plan the core keeps as a v2 plan; for any other
   * plan file it shows nothing. Titled "This run" and folded by default to its newest few lines in plain words (the
   * core's full wording is behind "Show details"); folding only folds, it never takes the view away during a run.
   */
  import ChevronDown from "@lucide/svelte/icons/chevron-down";
  import ChevronRight from "@lucide/svelte/icons/chevron-right";
  import { api, type Project } from "$lib/api";
  import {
    afterFailedRead,
    doingLine,
    groups,
    headline,
    laneColumns,
    latestLines,
    lineText,
    live,
    mergeLines,
    newestId,
    plainLine,
    plainText,
    since,
    spendLine,
    meterLine,
    spendTotal,
    viewShown,
    waitingTitle,
    waitingYours,
    type RunScreen,
    type TimelineGroup,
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
  let shown = $derived(viewShown(isV2, screen, lines));
  let parts = $derived(groups(lines, screen?.run?.id ?? null));
  let latest = $derived(latestLines(lines, screen?.run?.id ?? null));
  /** Several agents at a time: the lanes side by side, each with its step's newest lines. */
  let lanes = $derived(laneColumns(screen, lines, screen?.run?.id ?? null));

  /** Folded by default: the newest lines only. Folding only folds; the view stays while a run works. */
  let open = $state(false);
  /** The timeline rows with every word the core wrote (paths, ids), only when asked. */
  let details = $state(false);
  /** The timeline groups the owner opened or folded, by run id; untouched ones follow `groupOpen`. */
  let groupFold = $state<Record<string, boolean>>({});
  const groupOpen = (g: TimelineGroup) => groupFold[g.runId] ?? g.runId === (screen?.run?.id ?? parts.at(-1)?.runId);
  const row = (l: TimelineLine) => (details ? lineText(l) : plainLine(l));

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
      // One failed read in the middle of a run keeps what the view showed.
      isV2 = afterFailedRead(isV2, fresh, false);
      screen = afterFailedRead(screen, fresh, null);
    }
  }

  /** Reads the run again now: something the window did changed what the run waits for (the start form signed). */
  export function reload(): void {
    void refresh(false);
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
    open = false;
    details = false;
    groupFold = {};
    void refresh(true);
  });

  $effect(() => {
    if (!polling) return;
    const t = setInterval(() => void refresh(false), 3000);
    return () => clearInterval(t);
  });
</script>

{#if shown && screen}
  <div class="run-screen" class:folded={!open}>
    <div class="head">
      <button type="button" class="fold" aria-expanded={open} onclick={() => (open = !open)}>
        {#if open}<ChevronDown size={14} />{:else}<ChevronRight size={14} />{/if}
        <strong>This run</strong>
      </button>
      <span class="hint">{headline(screen, now)}</span>
      {#if lines.length}
        <button type="button" class="link" onclick={() => (details = !details)}
          >{details ? "Hide details" : "Show details"}</button
        >
      {/if}
    </div>

    {#if !open}
      <!-- Folded: what waits, and the newest few lines; everything else is one click away. -->
      {#each screen.waiting as w, i (i)}
        <div class="wait {w.kind}">
          <strong>{waitingTitle(w)}</strong>: {details ? w.text : plainText(w.text)}
          {#if w.inbox && cardOf(w.inbox)}
            <button type="button" class="answer" onclick={() => openQuestion(w.inbox!)}>Answer it</button>
          {/if}
        </div>
      {/each}
      {#if lanes.length}
        {@render laneView()}
      {:else if latest.length}
        <ol class="timeline">
          {#each latest as l (l.id)}
            <li class="actor-{l.actor}">{row(l)}</li>
          {/each}
        </ol>
      {:else}
        {#each screen.doing as d (d.step)}<p class="row">{doingLine(d)}</p>{/each}
      {/if}
      <button type="button" class="link more" onclick={() => (open = true)}>Show all of it</button>
    {:else}
      <section>
        <h4>Doing now</h4>
        {#if lanes.length}
          {@render laneView()}
        {:else if screen.doing.length}
          {#each screen.doing as d (d.step)}
            <p class="row">
              {doingLine(d)}{#if d.since}<span class="hint"> · at work for {since(d.since, now)}</span>{/if}
            </p>
            {#if d.piece}<p class="row hint">{d.piece}</p>{/if}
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
          {#if meterLine(screen.meter)}<p class="hint">Run: {meterLine(screen.meter)}</p>{/if}
          {#each screen.spend as p (p.step)}
            <p class="row small">{spendLine(p)}</p>
            {#if meterLine(p.meter)}<p class="row small hint">{meterLine(p.meter)}</p>{/if}
          {/each}
        </section>
      {/if}

      {#if lines.length}
        <section>
          <h4>Timeline</h4>
          {#each parts as g (g.runId)}
            <details
              open={groupOpen(g)}
              ontoggle={(e) => (groupFold = { ...groupFold, [g.runId]: e.currentTarget.open })}
            >
              <summary>{g.title} <span class="hint">· {g.lines.length} lines</span></summary>
              <ol class="timeline">
                {#each g.lines as l (l.id)}
                  <li class="actor-{l.actor}">{row(l)}</li>
                {/each}
              </ol>
            </details>
          {/each}
        </section>
      {/if}
    {/if}
  </div>
{/if}

{#snippet laneView()}
  <div class="lanes">
    {#each lanes as c (c.lane)}
      <div class="lane">
        <div class="lane-head">Lane {c.lane}</div>
        <p class="row">
          {doingLine(c.doing)}{#if c.doing.since}<span class="hint">
              · at work for {since(c.doing.since, now)}</span
            >{/if}
        </p>
        {#if c.doing.piece}<p class="row hint">{c.doing.piece}</p>{/if}
        {#if c.lines.length}
          <ol class="timeline">
            {#each c.lines as l (l.id)}
              <li class="actor-{l.actor}">{row(l)}</li>
            {/each}
          </ol>
        {/if}
      </div>
    {/each}
  </div>
{/snippet}

<style>
  .lanes {
    display: grid;
    grid-template-columns: repeat(auto-fit, minmax(220px, 1fr));
    gap: var(--qx-space-2);
  }
  .lane {
    min-width: 0;
    padding: var(--qx-space-2);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-card);
  }
  .lane-head {
    font-size: var(--qx-text-small);
    font-weight: 600;
  }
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
  .fold {
    display: inline-flex;
    gap: 4px;
    align-items: center;
    padding: 0;
    border: none;
    background: none;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }
  .link {
    margin-left: auto;
    padding: 0;
    border: none;
    background: none;
    color: var(--qx-accent);
    font: inherit;
    font-size: var(--qx-text-small);
    cursor: pointer;
  }
  .link.more {
    display: block;
    margin: var(--qx-space-2) 0 0;
  }
  .folded .wait {
    padding: var(--qx-space-1) 0;
    border-top: none;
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
