<script lang="ts">
  /**
   * Tasks and Reminders (T1, T2; docs/PLAN-TASKS.md): the shown machine's own list, kept and run by its master with no
   * window open. One page with two modes: Reminders (a message at a time, highlighted; Done or Snooze in the Inbox) and
   * Tasks (commands run in order, once, on a timer or when asked; each run reported). Pause, edit, run now or delete.
   */
  import { shownError } from "$lib/stores/linkState.svelte";
  import Plus from "@lucide/svelte/icons/plus";
  import Play from "@lucide/svelte/icons/play";
  import Pause from "@lucide/svelte/icons/pause";
  import Pencil from "@lucide/svelte/icons/pencil";
  import Trash from "@lucide/svelte/icons/trash";
  import History from "@lucide/svelte/icons/history";
  import BellRing from "@lucide/svelte/icons/bell-ring";
  import ListTodo from "@lucide/svelte/icons/list-todo";
  import { ask } from "$lib/stores/confirm.svelte";
  import { projects } from "$lib/stores/projects.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { inbox, isOpenReminder } from "$lib/stores/inbox.svelte";
  import { shownPlace } from "$lib/remote";
  import { ui } from "$lib/stores/ui.svelte";
  import {
    tasks,
    whenText,
    clockText,
    localInput,
    type Task,
    type TaskRun,
    type NewTask,
    type Schedule,
  } from "$lib/stores/tasks.svelte";
  import IconButton from "./IconButton.svelte";

  let { mode }: { mode: "tasks" | "reminders" } = $props();

  const reminders = $derived(mode === "reminders");
  const place = $derived((void settings.machine, shownPlace()));
  const shown = $derived(reminders ? tasks.reminders : tasks.tasks);
  /** Reminders that came and wait for Done or Snooze, on the shown machine. */
  const waiting = $derived(
    inbox.items.filter((i) => isOpenReminder(i) && (i.master ?? null) === settings.machine && !i.offline),
  );

  $effect(() => {
    void settings.machine;
    void tasks.show();
  });

  type Repeat = "none" | "every" | "daily" | "manual";

  interface Form {
    id: string | null;
    title: string;
    text: string;
    commands: string;
    projectId: string;
    repeat: Repeat;
    at: string;
    everyN: number;
    everyUnit: "m" | "h" | "d";
    daily: string;
    days: number[];
    missed: "once" | "skip";
    minutes: number;
    email: boolean;
    sms: boolean;
  }

  let form = $state<Form | null>(null);
  let formError = $state("");
  let busy = $state(false);
  let historyOf = $state<string | null>(null);
  let history = $state<TaskRun[]>([]);
  /** Whether email and SMS are set up on the shown machine (read when the form opens). */
  let ready = $state<{ emailReady: boolean; smsReady: boolean } | null>(null);
  $effect(() => {
    if (!form) return;
    void tasks.sending().then((s) => (ready = s));
  });

  const DAYS = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

  function blank(): Form {
    const inAnHour = Math.ceil((Date.now() + 3_600_000) / 300_000) * 300_000;
    return {
      id: null,
      title: "",
      text: "",
      commands: "",
      projectId: "",
      repeat: reminders ? "none" : "manual",
      at: localInput(inAnHour),
      everyN: reminders ? 1 : 12,
      everyUnit: reminders ? "d" : "h",
      daily: "09:00",
      days: [],
      missed: "once",
      minutes: 10,
      email: false,
      sms: false,
    };
  }

  function edit(t: Task): void {
    const f = blank();
    f.id = t.id;
    f.title = t.title;
    f.projectId = t.projectId ?? "";
    f.missed = t.missed;
    f.email = t.tell.includes("email");
    f.sms = t.tell.includes("sms");
    for (const j of t.jobs) {
      if (j.kind === "remind") f.text = j.text;
      else {
        f.commands += (f.commands ? "\n" : "") + j.command;
        if (j.minutes) f.minutes = j.minutes;
      }
    }
    const s = t.schedule;
    if (s.kind === "once") {
      f.repeat = "none";
      f.at = localInput(Math.max(s.at, Date.now()));
    } else if (s.kind === "every") {
      f.repeat = "every";
      const [n, u] =
        s.minutes % 1440 === 0
          ? [s.minutes / 1440, "d"]
          : s.minutes % 60 === 0
            ? [s.minutes / 60, "h"]
            : [s.minutes, "m"];
      f.everyN = n as number;
      f.everyUnit = u as Form["everyUnit"];
      if (t.nextAt) f.at = localInput(t.nextAt);
    } else if (s.kind === "daily") {
      f.repeat = "daily";
      f.daily = s.time;
      f.days = [...s.days];
    } else f.repeat = "manual";
    form = f;
    formError = "";
  }

  function scheduleOf(f: Form): Schedule | string {
    const at = f.at ? new Date(f.at).getTime() : NaN;
    switch (f.repeat) {
      case "none":
        if (Number.isNaN(at)) return "When should it come?";
        return { kind: "once", at };
      case "every": {
        const per = { m: 1, h: 60, d: 1440 }[f.everyUnit];
        if (!(f.everyN > 0)) return "Every how often?";
        return { kind: "every", minutes: Math.round(f.everyN * per), from: Number.isNaN(at) ? Date.now() : at };
      }
      case "daily":
        if (!/^\d{1,2}:\d{2}$/.test(f.daily)) return "At what time each day?";
        return { kind: "daily", time: f.daily, days: [...f.days].sort() };
      default:
        return { kind: "manual" };
    }
  }

  async function save(): Promise<void> {
    if (!form || busy) return;
    const f = form;
    const schedule = scheduleOf(f);
    if (typeof schedule === "string") {
      formError = schedule;
      return;
    }
    const commands = f.commands
      .split("\n")
      .map((c) => c.trim())
      .filter(Boolean);
    if (reminders && !f.text.trim()) {
      formError = "What should the reminder say?";
      return;
    }
    if (!reminders && !commands.length) {
      formError = "Which command should it run? One per line; they run in order.";
      return;
    }
    const task: NewTask = {
      kind: reminders ? "reminder" : "task",
      title: f.title.trim(),
      projectId: f.projectId || null,
      jobs: reminders
        ? [{ kind: "remind", text: f.text.trim() }]
        : commands.map((command) => ({ kind: "command" as const, command, minutes: f.minutes })),
      schedule,
      missed: f.missed,
      tell: ["banner", ...(f.email ? ["email"] : []), ...(f.sms ? ["sms"] : [])],
    };
    busy = true;
    const done = f.id ? await tasks.update(f.id, task) : await tasks.add(task);
    busy = false;
    if (done) form = null;
    else formError = tasks.error;
  }

  async function remove(t: Task): Promise<void> {
    const ok = await ask(`Delete "${t.title}"? Its history goes with it.`, {
      title: reminders ? "Delete reminder" : "Delete task",
      kind: "warning",
      okLabel: "Delete",
      cancelLabel: "Keep",
    });
    if (ok) await tasks.remove(t.id);
  }

  async function showHistory(t: Task): Promise<void> {
    if (historyOf === t.id) {
      historyOf = null;
      return;
    }
    historyOf = t.id;
    history = await tasks.runs(t.id);
  }

  // A run that ends while its history is open shows in it.
  $effect(() => {
    const id = historyOf;
    if (!id) return;
    void tasks.list.find((t) => t.id === id)?.lastAt;
    void tasks.runs(id).then((r) => {
      if (historyOf === id) history = r;
    });
  });

  function stateText(t: Task): string {
    if (t.running) return "running";
    if (t.state === "paused") return "paused";
    if (t.state === "done") return reminders ? "done" : "ran";
    // A task run only when asked says so once, in its schedule.
    return t.nextAt ? `next ${clockText(t.nextAt)}` : "";
  }

  function runText(r: TaskRun): string {
    if (r.by === "skipped") return "skipped";
    if (r.ok === null) return "running";
    return r.ok ? "done" : "failed";
  }

  function toggleDay(d: number): void {
    if (!form) return;
    form.days = form.days.includes(d) ? form.days.filter((x) => x !== d) : [...form.days, d];
  }
</script>

<div class="tasks">
  <h2>
    {#if reminders}<BellRing size={16} /> Reminders{:else}<ListTodo size={16} /> Tasks{/if}
  </h2>
  <p class="muted">
    {#if reminders}
      Reminders on {place}. When one is due you get a banner and a highlighted Inbox item with Done and Snooze, even
      with Jagnar's window closed. Ask in a chat too: "remind me at 5 to call the bank".
    {:else}
      Jobs {place} runs by itself: once, on a timer, or when you press Run. Commands run one after another and stop at the
      first that fails; each run leaves a report in the Inbox and its history here. Agent jobs and plan lists come next.
    {/if}
  </p>

  {#if reminders && waiting.length}
    <h3>Due now</h3>
    {#each waiting as item (item.id)}
      <div class="due">
        <strong>{item.title}</strong>
        <span class="muted">{item.text}</span>
        <button type="button" class="btn" onclick={() => (ui.inboxOpen = true)}>Open in the Inbox</button>
      </div>
    {/each}
  {/if}

  {#if shownError(tasks.error) && !form}<p class="error">{shownError(tasks.error)}</p>{/if}

  <div class="bar">
    <span class="spacer"></span>
    <button
      type="button"
      class="btn primary"
      onclick={() => {
        form = blank();
        formError = "";
      }}><Plus size={13} /> {reminders ? "New reminder" : "New task"}</button
    >
  </div>

  {#if form}
    <form
      class="edit"
      onsubmit={(e) => {
        e.preventDefault();
        void save();
      }}
    >
      {#if reminders}
        <!-- svelte-ignore a11y_autofocus -->
        <input bind:value={form.text} placeholder="What to remind you of" maxlength="2000" autofocus />
      {:else}
        <!-- svelte-ignore a11y_autofocus -->
        <input
          bind:value={form.title}
          placeholder="Name (for example: Check the mail service)"
          maxlength="200"
          autofocus
        />
        <textarea
          bind:value={form.commands}
          rows="3"
          spellcheck="false"
          class="mono"
          placeholder="Commands, one per line, run in order (for example: systemctl is-active postfix)"></textarea>
        <div class="row">
          <label class="check"
            >In
            <select bind:value={form.projectId} aria-label="Project">
              <option value="">the home folder</option>
              {#each projects.list as p (p.id)}<option value={p.id}>{projects.shownName(p)}</option>{/each}
            </select>
          </label>
          <label class="check"
            >Time limit per command
            <input type="number" min="1" max="1440" bind:value={form.minutes} class="num" /> min</label
          >
        </div>
      {/if}

      <div class="row" role="radiogroup" aria-label="When">
        {#each (reminders ? ["none", "every", "daily"] : ["manual", "none", "every", "daily"]) as Repeat[] as r (r)}
          <label class="part" class:on={form.repeat === r}>
            <input type="radio" name="repeat" value={r} bind:group={form.repeat} />
            {r === "none" ? "Once" : r === "every" ? "Every…" : r === "daily" ? "Daily" : "When I press Run"}
          </label>
        {/each}
      </div>
      {#if form.repeat === "none"}
        <div class="row">
          <label class="check">At <input type="datetime-local" bind:value={form.at} /></label>
          {#each [[10, "In 10 min"], [60, "In 1 h"]] as [m, label] (m)}
            <button
              type="button"
              class="btn"
              onclick={() => form && (form.at = localInput(Date.now() + (m as number) * 60_000))}>{label}</button
            >
          {/each}
        </div>
      {:else if form.repeat === "every"}
        <div class="row">
          <label class="check"
            >Every <input type="number" min="1" bind:value={form.everyN} class="num" />
            <select bind:value={form.everyUnit} aria-label="Unit">
              <option value="m">minutes</option>
              <option value="h">hours</option>
              <option value="d">days</option>
            </select></label
          >
          <label class="check">first at <input type="datetime-local" bind:value={form.at} /></label>
        </div>
      {:else if form.repeat === "daily"}
        <div class="row">
          <label class="check">At <input type="time" bind:value={form.daily} /></label>
          {#each DAYS as d, i (d)}
            <label class="part small" class:on={form.days.includes(i + 1)}>
              <input type="checkbox" checked={form.days.includes(i + 1)} onchange={() => toggleDay(i + 1)} />{d}
            </label>
          {/each}
          <span class="muted">{form.days.length ? "" : "(no day ticked: every day)"}</span>
        </div>
      {/if}
      {#if form.repeat !== "manual"}
        <div class="row">
          <label class="check"
            >If {place} was off at that time:
            <select bind:value={form.missed} aria-label="Missed time">
              <option value="once">run once when it is back</option>
              <option value="skip">skip to the next time</option>
            </select></label
          >
        </div>
      {/if}
      <div class="row">
        <span class="check">Also tell me by</span>
        <label class="check"><input type="checkbox" bind:checked={form.email} /> email</label>
        <label class="check"><input type="checkbox" bind:checked={form.sms} /> SMS</label>
        {#if (form.email && ready && !ready.emailReady) || (form.sms && ready && !ready.smsReady)}
          <span class="muted"
            >Not set up on {place} yet:
            <button type="button" class="link" onclick={() => ui.openSettings("notifications")}
              >Settings, Notifications, Email and SMS</button
            ></span
          >
        {/if}
      </div>
      {#if formError}<p class="error">{formError}</p>{/if}
      <div class="row">
        <button type="submit" class="btn primary" disabled={busy}>{form.id ? "Save" : "Add"}</button>
        <button type="button" class="btn" onclick={() => (form = null)}>Cancel</button>
      </div>
    </form>
  {/if}

  {#each shown as t (t.id)}
    <div class="entry" class:reminder={reminders} class:off={t.state !== "on"}>
      <div class="head">
        <strong>{t.title}</strong>
        <span class="muted">{whenText(t.schedule)}</span>
        {#if t.tell.some((w) => w !== "banner")}<span class="muted small"
            >+ {t.tell
              .filter((w) => w !== "banner")
              .map((w) => (w === "sms" ? "SMS" : w))
              .join(", ")}</span
          >{/if}
        <span class="state" class:running={t.running} class:failed={t.lastOk === false && !t.running}
          >{stateText(t)}</span
        >
        <span class="spacer"></span>
        {#if !reminders}
          <IconButton label="Run now" onclick={() => void tasks.runNow(t.id)}><Play size={13} /></IconButton>
        {/if}
        {#if t.state === "on"}
          <IconButton label="Pause" onclick={() => void tasks.setOn(t.id, false)}><Pause size={13} /></IconButton>
        {:else}
          <IconButton
            label={t.state === "done" ? "Turn on again" : "Resume"}
            onclick={() => void tasks.setOn(t.id, true)}><Play size={13} /></IconButton
          >
        {/if}
        <IconButton label="History" onclick={() => void showHistory(t)}><History size={13} /></IconButton>
        <IconButton label="Edit" onclick={() => edit(t)}><Pencil size={13} /></IconButton>
        <IconButton label="Delete" onclick={() => void remove(t)}><Trash size={13} /></IconButton>
      </div>
      {#if !reminders}
        <p class="body mono">{t.jobs.map((j) => (j.kind === "command" ? j.command : "")).join("  →  ")}</p>
        {#if t.lastAt}
          <p class="body last" class:failed={t.lastOk === false}>
            Last run {clockText(t.lastAt)}: {t.lastOk === null ? "skipped" : t.lastOk ? "done" : "failed"}{t.lastText
              ? ` · ${t.lastText.split("\n").slice(-2).join(" ").slice(0, 200)}`
              : ""}
          </p>
        {/if}
      {/if}
      {#if historyOf === t.id}
        <div class="history">
          {#each history as r (r.id)}
            <div class="run">
              <span class="muted"
                >{clockText(r.startedAt)}{r.late ? " (late)" : ""}{r.by === "now" ? " · asked" : ""}</span
              >
              <span class="state" class:failed={r.ok === false}>{runText(r)}</span>
              {#each r.report.filter((j) => j.text) as j, i (i)}
                <pre>{j.job && !reminders ? `$ ${j.job}\n` : ""}{j.text}</pre>
              {/each}
            </div>
          {:else}
            <p class="muted">Not run yet.</p>
          {/each}
        </div>
      {/if}
    </div>
  {:else}
    {#if tasks.loaded && !form}
      <p class="muted">
        {reminders
          ? "No reminders yet."
          : "No tasks yet. For example: every 12 hours, check that the mail service on a server works."}
      </p>
    {/if}
  {/each}
</div>

<style>
  .tasks {
    max-width: 860px;
  }

  h2,
  h3 {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: var(--qx-space-3) 0 var(--qx-space-2);
  }

  h2 {
    font-size: 15px;
  }

  h3 {
    font-size: 13px;
  }

  .muted {
    margin: 4px 0;
    color: var(--qx-text-secondary);
  }

  .error {
    color: var(--qx-status-failed);
  }

  .bar,
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 6px;
    margin: var(--qx-space-2) 0;
  }

  .spacer {
    flex: 1;
  }

  input:not([type="checkbox"]):not([type="radio"]),
  select,
  textarea {
    min-width: 0;
    padding: 4px 8px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: var(--qx-bg-window);
    color: var(--qx-text);
    font: inherit;
    user-select: text;
  }

  input:focus,
  select:focus,
  textarea:focus {
    outline: none;
    border-color: var(--qx-accent);
  }

  textarea {
    resize: vertical;
  }

  .mono {
    font-family: var(--qx-font-mono, monospace);
  }

  .num {
    width: 64px;
  }

  .small {
    font-size: var(--qx-text-small);
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--qx-accent);
    font: inherit;
    cursor: pointer;
  }

  .edit {
    display: grid;
    gap: 6px;
    margin-bottom: var(--qx-space-3);
    padding: var(--qx-space-2) var(--qx-space-3);
    border: 1px solid var(--qx-accent);
    border-radius: var(--qx-radius-card);
  }

  .check {
    display: inline-flex;
    align-items: center;
    gap: 6px;
    color: var(--qx-text-secondary);
  }

  .part {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 26px;
    padding: 0 9px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    cursor: pointer;
  }

  .part.small {
    padding: 0 6px;
  }

  .part.on {
    border-color: var(--qx-accent);
    color: var(--qx-accent);
  }

  .part input {
    margin: 0;
  }

  .btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 26px;
    padding: 0 9px;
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

  .entry {
    padding: 6px var(--qx-space-2);
    border-bottom: 1px solid var(--qx-border);
  }

  /* Reminders are shown highlighted (T2). */
  .entry.reminder {
    border: 1px solid color-mix(in srgb, var(--qx-status-waiting) 55%, var(--qx-border));
    border-left-width: 3px;
    border-radius: var(--qx-radius-card);
    margin-bottom: 6px;
    background: color-mix(in srgb, var(--qx-status-waiting) 7%, transparent);
  }

  .entry.off {
    opacity: 0.7;
  }

  .due {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin-bottom: 6px;
    padding: 6px var(--qx-space-2);
    border: 1px solid var(--qx-status-waiting);
    border-left-width: 3px;
    border-radius: var(--qx-radius-card);
    background: color-mix(in srgb, var(--qx-status-waiting) 12%, transparent);
  }

  .head {
    display: flex;
    align-items: center;
    flex-wrap: wrap;
    gap: 8px;
  }

  .state {
    font-size: var(--qx-text-small);
    color: var(--qx-text-muted);
  }

  .state.running {
    color: var(--qx-status-running);
  }

  .state.failed,
  .last.failed {
    color: var(--qx-status-failed);
  }

  .body {
    margin: 2px 0;
    color: var(--qx-text-secondary);
    font-size: var(--qx-text-small);
    word-break: break-word;
  }

  .history {
    margin: 4px 0 4px var(--qx-space-3);
  }

  .run {
    padding: 4px 0;
    border-top: 1px dashed var(--qx-border);
  }

  .run pre {
    margin: 2px 0;
    max-height: 180px;
    overflow: auto;
    padding: 4px 8px;
    border-radius: 6px;
    background: var(--qx-bg-window);
    white-space: pre-wrap;
    font-family: var(--qx-font-mono, monospace);
    font-size: var(--qx-text-small);
    user-select: text;
  }
</style>
