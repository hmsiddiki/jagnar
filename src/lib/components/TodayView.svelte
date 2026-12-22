<script lang="ts">
  /**
   * The Organiser's Today tab (PLAN-VOICE-HANDS 29, owner 2026-12-22): reminders that came and wait for Done or Snooze,
   * overdue and today's reminders, the next 7 days, tasks running now or whose last run failed, and what the voice
   * added in the last day. Done and Snooze answer the Inbox item as the Inbox does; Edit opens the item in its own
   * tab's form; Run and Stop are the Tasks tab's own calls.
   */
  import Play from "@lucide/svelte/icons/play";
  import Square from "@lucide/svelte/icons/square";
  import Pencil from "@lucide/svelte/icons/pencil";
  import Mic from "@lucide/svelte/icons/mic";
  import { ui } from "$lib/stores/ui.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { projects } from "$lib/stores/projects.svelte";
  import { inbox, isOpenReminder, type AnswerChoice, type InboxItem } from "$lib/stores/inbox.svelte";
  import { shownError } from "$lib/stores/linkState.svelte";
  import { tasks, clockText, whenText, type Task } from "$lib/stores/tasks.svelte";
  import { matchesProject, todayView } from "$lib/organiser";
  import IconButton from "./IconButton.svelte";
  import QuickReminder from "./QuickReminder.svelte";

  $effect(() => {
    void settings.machine;
    void tasks.show();
  });

  // The clock moves the items between the parts: read again each minute.
  let now = $state(Date.now());
  $effect(() => {
    const timer = setInterval(() => (now = Date.now()), 60_000);
    return () => clearInterval(timer);
  });

  const taskOf = (i: InboxItem) => (i.source as { taskId?: string } | null | undefined)?.taskId ?? "";

  /** Reminders that came on the shown machine and wait for Done or Snooze. */
  const waitingAll = $derived(
    inbox.items.filter((i) => isOpenReminder(i) && (i.master ?? null) === settings.machine && !i.offline),
  );
  const waiting = $derived(
    waitingAll.filter((i) =>
      matchesProject(tasks.list.find((t) => t.id === taskOf(i))?.projectId ?? null, ui.organiserProject),
    ),
  );
  const view = $derived(
    todayView(
      tasks.list.filter((t) => matchesProject(t.projectId, ui.organiserProject)),
      now,
      new Set(waitingAll.map(taskOf)),
    ),
  );
  const parts = $derived(
    [
      { id: "running", label: "Running now", items: view.running },
      { id: "failed", label: "Last run failed", items: view.failed },
      { id: "overdue", label: "Overdue", items: view.overdue },
      { id: "today", label: "Today", items: view.today },
      { id: "week", label: "Next 7 days", items: view.week },
      { id: "voice", label: "Added by voice", items: view.byVoice },
    ].filter((p) => p.items.length),
  );

  const SNOOZE: { choice: AnswerChoice; label: string }[] = [
    { choice: "snooze10", label: "10 min" },
    { choice: "snooze60", label: "1 hour" },
    { choice: "tomorrow", label: "Tomorrow" },
  ];

  let answering = $state<string | null>(null);
  async function answer(item: InboxItem, choice: AnswerChoice): Promise<void> {
    answering = item.id;
    await inbox.answer(item.id, { choice });
    answering = null;
  }

  function projectName(id: string | null | undefined): string {
    if (!id) return "";
    const p = projects.list.find((x) => x.id === id);
    return p ? projects.shownName(p) : "another project";
  }

  function edit(t: Task): void {
    ui.organiserEdit = t.id;
    ui.organiserTab = t.kind === "reminder" ? "reminders" : "tasks";
  }

  /** The row's time: when it comes next, or how the last run ended. */
  function when(t: Task): string {
    if (t.running) return "running";
    if (t.kind === "task" && t.lastOk === false && t.lastAt) return `failed ${clockText(t.lastAt, now)}`;
    if (t.nextAt) return clockText(t.nextAt, now);
    return whenText(t.schedule);
  }
</script>

<div class="today">
  <QuickReminder />

  {#if shownError(tasks.error)}<p class="error">{shownError(tasks.error)}</p>{/if}

  {#if waiting.length}
    <h3>Due now</h3>
    {#each waiting as item (item.id)}
      {@const t = tasks.list.find((x) => x.id === taskOf(item))}
      <div class="row due">
        <div class="main">
          <strong>{item.title}</strong>
          <span class="muted small">{item.text}</span>
          {#if t?.projectId}<span class="tag">{projectName(t.projectId)}</span>{/if}
          {#if t?.from === "voice"}<span class="tag voice"><Mic size={10} /> by voice</span>{/if}
        </div>
        <div class="acts">
          <button
            type="button"
            class="btn primary"
            disabled={answering === item.id}
            onclick={() => answer(item, "done")}>Done</button
          >
          <span class="muted small">Snooze</span>
          {#each SNOOZE as s (s.choice)}
            <button type="button" class="btn" disabled={answering === item.id} onclick={() => answer(item, s.choice)}
              >{s.label}</button
            >
          {/each}
          {#if t}<IconButton label="Edit" onclick={() => edit(t)}><Pencil size={13} /></IconButton>{/if}
        </div>
      </div>
    {/each}
  {/if}

  {#each parts as p (p.id)}
    <h3 class:failed={p.id === "failed" || p.id === "overdue"}>
      {p.label} <span class="count">{p.items.length}</span>
    </h3>
    {#each p.items as t (t.id)}
      <div class="row" class:reminder={t.kind === "reminder"}>
        <div class="main">
          <strong>{t.title}</strong>
          <span
            class="when"
            class:failed={t.kind === "task" && t.lastOk === false && !t.running}
            class:running={t.running}>{when(t)}</span
          >
          {#if t.kind === "task"}<span class="muted small">task</span>{/if}
          {#if t.projectId}<span class="tag">{projectName(t.projectId)}</span>{/if}
          {#if t.from === "voice"}<span class="tag voice"><Mic size={10} /> by voice</span>{/if}
        </div>
        <div class="acts">
          {#if t.kind === "task"}
            {#if t.running}
              <IconButton label="Stop: the current job ends, the rest do not run" onclick={() => void tasks.stop(t.id)}
                ><Square size={13} /></IconButton
              >
            {:else}
              <IconButton label="Run now" onclick={() => void tasks.runNow(t.id)}><Play size={13} /></IconButton>
            {/if}
          {/if}
          <IconButton label="Edit" onclick={() => edit(t)}><Pencil size={13} /></IconButton>
        </div>
      </div>
    {/each}
  {/each}

  {#if tasks.loaded && !waiting.length && !parts.length}
    <p class="empty">
      {ui.organiserProject === "all"
        ? "Nothing due today and nothing needs you. Add a reminder above, or ask the voice."
        : "Nothing due today here. Pick All to see everything."}
    </p>
  {/if}
</div>

<style>
  .today {
    max-width: 860px;
  }

  h3 {
    display: flex;
    align-items: center;
    gap: 6px;
    margin: var(--qx-space-3) 0 var(--qx-space-2);
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.02em;
    text-transform: uppercase;
    color: var(--qx-text-secondary);
  }

  h3.failed {
    color: var(--qx-status-failed);
  }

  .count {
    padding: 0 6px;
    border-radius: 8px;
    background: var(--qx-bg-raised);
    color: var(--qx-text-muted);
    font-weight: 500;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-bottom: 4px;
    padding: 6px var(--qx-space-2);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-card);
  }

  .row.reminder {
    border-color: color-mix(in srgb, var(--qx-status-waiting) 45%, var(--qx-border));
    border-left-width: 3px;
    background: color-mix(in srgb, var(--qx-status-waiting) 6%, transparent);
  }

  .row.due {
    border-color: var(--qx-status-waiting);
    border-left-width: 3px;
    background: color-mix(in srgb, var(--qx-status-waiting) 12%, transparent);
  }

  .main {
    display: flex;
    flex: 1 1 260px;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    min-width: 0;
  }

  .acts {
    display: flex;
    align-items: center;
    gap: 4px;
  }

  .when {
    font-size: var(--qx-text-small);
    color: var(--qx-text-muted);
  }

  .when.running {
    color: var(--qx-status-running);
  }

  .when.failed {
    color: var(--qx-status-failed);
  }

  .tag {
    display: inline-flex;
    align-items: center;
    gap: 3px;
    padding: 0 6px;
    border: 1px solid var(--qx-border);
    border-radius: 8px;
    font-size: 11px;
    line-height: 16px;
    color: var(--qx-text-secondary);
  }

  .tag.voice {
    border-color: color-mix(in srgb, var(--qx-accent) 45%, var(--qx-border));
    color: var(--qx-accent);
  }

  .muted {
    color: var(--qx-text-secondary);
  }

  .small {
    font-size: var(--qx-text-small);
  }

  .error {
    color: var(--qx-status-failed);
  }

  .empty {
    margin: var(--qx-space-4) 0;
    color: var(--qx-text-secondary);
  }

  .btn {
    display: inline-flex;
    align-items: center;
    height: 24px;
    padding: 0 8px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: var(--qx-bg-panel);
    color: var(--qx-text);
    font: inherit;
    cursor: pointer;
  }

  .btn.primary {
    background: var(--qx-accent);
    border-color: var(--qx-accent);
    color: #fff;
  }

  .btn:disabled {
    opacity: 0.6;
    cursor: default;
  }
</style>
