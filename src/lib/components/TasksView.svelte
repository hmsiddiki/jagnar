<script lang="ts">
  /**
   * Tasks and Reminders (T1, T2; docs/PLAN-TASKS.md): the shown machine's own list, kept and run by its master with no
   * window open. One page with two modes: Reminders (a message at a time, highlighted; Done or Snooze in the Inbox) and
   * Tasks (jobs run in order, once, on a timer or when asked; each run reported). A job is a command, a project's plan
   * (several in a row are a plan list) or agent work said in words (T3). Pause, edit, run now or delete.
   */
  import { shownError } from "$lib/stores/linkState.svelte";
  import { gate } from "$lib/stores/gate.svelte";
  import Plus from "@lucide/svelte/icons/plus";
  import Play from "@lucide/svelte/icons/play";
  import Pause from "@lucide/svelte/icons/pause";
  import Square from "@lucide/svelte/icons/square";
  import Pencil from "@lucide/svelte/icons/pencil";
  import Trash from "@lucide/svelte/icons/trash";
  import History from "@lucide/svelte/icons/history";
  import BellRing from "@lucide/svelte/icons/bell-ring";
  import ListTodo from "@lucide/svelte/icons/list-todo";
  import { ask } from "$lib/stores/confirm.svelte";
  import { projects } from "$lib/stores/projects.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { inbox, isOpenReminder, type AnswerChoice, type InboxItem } from "$lib/stores/inbox.svelte";
  import { shownPlace } from "$lib/remote";
  import { ui } from "$lib/stores/ui.svelte";
  import {
    tasks,
    whenText,
    clockText,
    localInput,
    jobText,
    type Job,
    type Task,
    type TaskRun,
    type NewTask,
    type Schedule,
  } from "$lib/stores/tasks.svelte";
  import IconButton from "./IconButton.svelte";
  import SkillsPanel from "./SkillsPanel.svelte";
  import ArrowUp from "@lucide/svelte/icons/arrow-up";
  import X from "@lucide/svelte/icons/x";
  import { api, errorText } from "$lib/api";
  import { findTaskLists } from "$lib/plan/tasklist";
  import Mic from "@lucide/svelte/icons/mic";
  import QuickReminder from "./QuickReminder.svelte";
  import { groupByProject, groupReminders, matchesProject, projectOfFilter } from "$lib/organiser";

  let { mode }: { mode: "tasks" | "reminders" } = $props();

  const reminders = $derived(mode === "reminders");
  /** K5: the active skills' names, for a screen job (from the Skills panel below). */
  let skillNames = $state<string[]>([]);
  const place = $derived((void settings.machine, shownPlace()));
  /** The list of this tab that passes the Organiser's project filter (PLAN-VOICE-HANDS 29, owner 2026-12-22). */
  const shown = $derived(
    (reminders ? tasks.reminders : tasks.tasks).filter((t) => matchesProject(t.projectId, ui.organiserProject)),
  );
  // The clock moves reminders between the day groups: read again each minute.
  let now = $state(Date.now());
  $effect(() => {
    const timer = setInterval(() => (now = Date.now()), 60_000);
    return () => clearInterval(timer);
  });
  /** Reminders by day; tasks by project, "not in a project" last (PLAN-VOICE-HANDS 29). */
  // Those waiting in the Inbox show once, under Due now.
  const dayGroups = $derived.by(() => {
    const came = new Set(waiting.map(taskOf));
    return groupReminders(
      shown.filter((t) => !came.has(t.id)),
      now,
    );
  });
  const reminderParts = $derived(
    [
      { id: "overdue", label: "Overdue", items: dayGroups.overdue },
      { id: "today", label: "Today", items: dayGroups.today },
      { id: "week", label: "This week", items: dayGroups.week },
      { id: "later", label: "Later", items: dayGroups.later },
    ].filter((p) => p.items.length),
  );
  const projectGroups = $derived(
    groupByProject(
      shown,
      projects.list.map((p) => p.id),
    ),
  );
  /** The task an Inbox reminder came from. */
  const taskOf = (i: InboxItem) => (i.source as { taskId?: string } | null | undefined)?.taskId ?? "";
  /** Reminders that came and wait for Done or Snooze, on the shown machine. */
  const waiting = $derived(
    inbox.items.filter(
      (i) =>
        isOpenReminder(i) &&
        (i.master ?? null) === settings.machine &&
        !i.offline &&
        // Only those in the Organiser's project filter (PLAN-VOICE-HANDS 29).
        matchesProject(tasks.list.find((t) => t.id === taskOf(i))?.projectId, ui.organiserProject),
    ),
  );
  /** Done or Snooze on a reminder that came: the same answer the Inbox gives (PLAN-VOICE-HANDS 29). */
  let answering = $state<string | null>(null);
  async function answer(item: InboxItem, choice: AnswerChoice): Promise<void> {
    answering = item.id;
    await inbox.answer(item.id, { choice });
    answering = null;
  }

  $effect(() => {
    void settings.machine;
    void tasks.show();
  });

  type Repeat = "none" | "every" | "daily" | "manual";

  /** One job in the editor; only the fields of its kind are sent. */
  interface JobRow {
    kind: "command" | "plan" | "agent" | "screen";
    command: string;
    goal: string;
    skill: string;
    ownSteps: string;
    /** A screen job in Jagnar's own browser (off-screen) instead of on the owner's screen. */
    offscreen: boolean;
    minutes: number;
    projectId: string;
    file: string;
    steps: string;
    budget: string;
    check: boolean;
    prompt: string;
  }

  interface Form {
    id: string | null;
    title: string;
    text: string;
    jobs: JobRow[];
    projectId: string;
    repeat: Repeat;
    at: string;
    everyN: number;
    everyUnit: "m" | "h" | "d";
    daily: string;
    days: number[];
    missed: "once" | "skip";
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

  function blankJob(kind: JobRow["kind"] = "command", projectId = ""): JobRow {
    return {
      kind,
      command: "",
      goal: "",
      skill: "",
      ownSteps: "",
      // Owner 2026-12-04: most tasks run off-screen; the owner's screen is chosen when a job needs it.
      offscreen: true,
      minutes: 10,
      projectId,
      file: "",
      steps: "",
      budget: "",
      check: true,
      prompt: "",
    };
  }

  function rowOf(j: Job): JobRow | null {
    switch (j.kind) {
      case "command":
        return { ...blankJob("command"), command: j.command, minutes: j.minutes ?? 10 };
      case "plan":
        return {
          ...blankJob("plan", j.projectId),
          file: j.file,
          steps: j.steps ?? "",
          budget: j.budget != null ? String(j.budget) : "",
          check: j.check ?? true,
        };
      case "screen":
        return {
          ...blankJob("screen"),
          goal: j.goal,
          skill: j.skill ?? "",
          ownSteps: j.steps ?? "",
          offscreen: !!j.offscreen,
        };
      case "agent":
        return {
          ...blankJob("agent", j.projectId),
          prompt: j.prompt,
          budget: j.budget != null ? String(j.budget) : "",
        };
      default:
        return null;
    }
  }

  /** A row as the job the master keeps, or what is missing in it. */
  function jobOf(r: JobRow, n: number): Job | string {
    const budget = r.budget.trim() ? Number(r.budget) : undefined;
    if (budget !== undefined && !(budget >= 0)) return `Job ${n}: the budget is a number of dollars, or empty.`;
    switch (r.kind) {
      case "command":
        if (!r.command.trim()) return `Job ${n}: which command should it run?`;
        return { kind: "command", command: r.command.trim(), minutes: r.minutes };
      case "plan":
        if (!r.projectId) return `Job ${n}: which project's plan?`;
        if (!r.file.trim()) return `Job ${n}: which plan file?`;
        return {
          kind: "plan",
          projectId: r.projectId,
          file: r.file.trim(),
          ...(r.steps.trim() ? { steps: r.steps.trim() } : {}),
          ...(budget !== undefined ? { budget } : {}),
          check: r.check,
        };
      case "screen":
        if (!r.goal.trim()) return `Job ${n}: say what to do on the screen.`;
        return {
          kind: "screen",
          goal: r.goal.trim(),
          ...(r.skill ? { skill: r.skill } : {}),
          ...(!r.skill && r.ownSteps.trim() ? { steps: r.ownSteps.trim() } : {}),
          ...(r.offscreen ? { offscreen: true } : {}),
        };
      default:
        if (!r.prompt.trim()) return `Job ${n}: say what the agent should do.`;
        return {
          kind: "agent",
          projectId: r.projectId,
          prompt: r.prompt.trim(),
          ...(budget !== undefined ? { budget } : {}),
        };
    }
  }

  /** Plan files per project on the shown machine, read when a plan job picks that project. */
  let planFiles = $state<Record<string, string[] | "reading" | "failed">>({});
  $effect(() => {
    void settings.machine;
    planFiles = {};
  });
  $effect(() => {
    for (const r of form?.jobs ?? []) {
      if (r.kind !== "plan" || !r.projectId || planFiles[r.projectId]) continue;
      const id = r.projectId;
      planFiles[id] = "reading";
      api.files
        .markdown(id)
        .then((all) => (planFiles[id] = findTaskLists(all)))
        .catch(() => (planFiles[id] = "failed"));
    }
  });

  /** Plan and agent jobs with no project yet take the task's project. */
  function fillProjects(): void {
    if (!form?.projectId) return;
    for (const r of form.jobs) if (r.kind !== "command" && !r.projectId) r.projectId = form.projectId;
  }

  function moveUp(i: number): void {
    if (!form || i < 1) return;
    const jobs = [...form.jobs];
    [jobs[i - 1], jobs[i]] = [jobs[i], jobs[i - 1]];
    form.jobs = jobs;
  }

  function projectName(id: string): string {
    const p = projects.list.find((x) => x.id === id);
    return p ? projects.shownName(p) : "a project not on this machine";
  }

  function blank(): Form {
    const inAnHour = Math.ceil((Date.now() + 3_600_000) / 300_000) * 300_000;
    return {
      id: null,
      title: "",
      text: "",
      jobs: [blankJob()],
      // A new one takes the project the Organiser's filter picked (PLAN-VOICE-HANDS 29).
      projectId: projectOfFilter(ui.organiserProject) ?? "",
      repeat: reminders ? "none" : "manual",
      at: localInput(inAnHour),
      everyN: reminders ? 1 : 12,
      everyUnit: reminders ? "d" : "h",
      daily: "09:00",
      days: [],
      missed: "once",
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
    const rows: JobRow[] = [];
    for (const j of t.jobs) {
      if (j.kind === "remind") f.text = j.text;
      else {
        const r = rowOf(j);
        if (r) rows.push(r);
      }
    }
    if (rows.length) f.jobs = rows;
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
    if (reminders && !f.text.trim()) {
      formError = "What should the reminder say?";
      return;
    }
    const jobs: Job[] = [];
    if (reminders) jobs.push({ kind: "remind", text: f.text.trim() });
    else {
      if (!f.jobs.length) {
        formError = "Add a job: a command, a plan or agent work.";
        return;
      }
      for (const [i, r] of f.jobs.entries()) {
        const j = jobOf(r, i + 1);
        if (typeof j === "string") {
          formError = j;
          return;
        }
        jobs.push(j);
      }
    }
    const task: NewTask = {
      kind: reminders ? "reminder" : "task",
      title: f.title.trim(),
      projectId: f.projectId || null,
      jobs,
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
    if (r.ok === null) return r.endedAt ? "stopped" : "running";
    return r.ok ? "done" : "failed";
  }

  /** A run ended with no verdict: skipped (the last was still going) or stopped by the owner (T4). */
  function lastText(t: Task): string {
    if (t.lastOk === null) return t.lastText.startsWith("Stopped by you") ? "stopped" : "skipped";
    return t.lastOk ? "done" : "failed";
  }

  function toggleDay(d: number): void {
    if (!form) return;
    form.days = form.days.includes(d) ? form.days.filter((x) => x !== d) : [...form.days, d];
  }

  // The Today tab (or a "new" asked from elsewhere) opens an item in this tab's form, once the list has it
  // (PLAN-VOICE-HANDS 29, owner 2026-12-22).
  $effect(() => {
    const want = ui.organiserEdit;
    if (!want) return;
    if (want === "new") {
      ui.organiserEdit = null;
      form = blank();
      formError = "";
      return;
    }
    const t = tasks.list.find((x) => x.id === want);
    if (!t && !tasks.loaded) return;
    ui.organiserEdit = null;
    if (t && (t.kind === "reminder") === reminders) edit(t);
  });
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
      Jobs {place} runs by itself: once, on a timer, or when you press Run. A job is a command, a project's plan (several
      in a row are a plan list) or agent work said in words. They run one after another and stop at the first that fails;
      each run leaves a report in the Inbox and its history here. Ask in a chat too: "every night run PLAN.md".
    {/if}
  </p>

  {#if reminders}<QuickReminder />{/if}

  {#if reminders && waiting.length}
    <h3>Due now</h3>
    {#each waiting as item (item.id)}
      <div class="due">
        <strong>{item.title}</strong>
        <span class="muted">{item.text}</span>
        <span class="spacer"></span>
        <button type="button" class="btn primary" disabled={answering === item.id} onclick={() => answer(item, "done")}
          >Done</button
        >
        {#each [["snooze10", "10 min"], ["snooze60", "1 hour"], ["tomorrow", "Tomorrow"]] as [c, label] (c)}
          <button
            type="button"
            class="btn"
            disabled={answering === item.id}
            onclick={() => answer(item, c as AnswerChoice)}>{label}</button
          >
        {/each}
        <button type="button" class="link small" onclick={() => (ui.inboxOpen = true)}>Inbox</button>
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
        <div class="row">
          <label class="check"
            >Project
            <select bind:value={form.projectId} aria-label="Project">
              <option value="">none (on its own)</option>
              {#if form.projectId && !projects.list.some((p) => p.id === form?.projectId)}
                <option value={form.projectId}>{projectName(form.projectId)}</option>
              {/if}
              {#each projects.list as p (p.id)}<option value={p.id}>{projects.shownName(p)}</option>{/each}
            </select>
          </label>
        </div>
      {:else}
        <!-- svelte-ignore a11y_autofocus -->
        <input
          bind:value={form.title}
          placeholder="Name (for example: Check the mail service)"
          maxlength="200"
          autofocus
        />
        <div class="row">
          <label class="check"
            >Project
            <select bind:value={form.projectId} aria-label="Project" onchange={fillProjects}>
              <option value="">none (commands run in the home folder)</option>
              {#each projects.list as p (p.id)}<option value={p.id}>{projects.shownName(p)}</option>{/each}
            </select>
          </label>
        </div>
        <span class="check">Jobs, run in order; the first that fails stops the rest:</span>
        {#each form.jobs as r, i (i)}
          <div class="job">
            <div class="row">
              <span class="n">{i + 1}.</span>
              <select bind:value={r.kind} aria-label="Job {i + 1} kind" onchange={fillProjects}>
                <option value="command">Command</option>
                <option value="plan">Plan</option>
                <option value="agent">Agent work</option>
                <option value="screen">On the screen</option>
              </select>
              {#if r.kind === "plan" || r.kind === "agent"}
                <select bind:value={r.projectId} aria-label="Job {i + 1} project">
                  {#if r.kind === "agent"}
                    <option value="">no project (its own folder)</option>
                  {:else}
                    <option value="" disabled>pick a project</option>
                  {/if}
                  {#if r.projectId && !projects.list.some((p) => p.id === r.projectId)}
                    <option value={r.projectId}>{projectName(r.projectId)}</option>
                  {/if}
                  {#each projects.list as p (p.id)}<option value={p.id}>{projects.shownName(p)}</option>{/each}
                </select>
              {/if}
              <span class="spacer"></span>
              {#if i > 0}
                <IconButton label="Move up" onclick={() => moveUp(i)}><ArrowUp size={13} /></IconButton>
              {/if}
              {#if form.jobs.length > 1}
                <IconButton label="Remove job" onclick={() => form && (form.jobs = form.jobs.filter((_, k) => k !== i))}
                  ><X size={13} /></IconButton
                >
              {/if}
            </div>
            {#if r.kind === "command"}
              <input
                bind:value={r.command}
                spellcheck="false"
                class="mono"
                placeholder="A command (for example: systemctl is-active postfix)"
              />
              <label class="check"
                >Time limit <input type="number" min="1" max="1440" bind:value={r.minutes} class="num" /> min</label
              >
            {:else if r.kind === "plan"}
              {@const files = r.projectId ? planFiles[r.projectId] : undefined}
              <div class="row">
                {#if Array.isArray(files) && (files.length || r.file)}
                  <select bind:value={r.file} aria-label="Job {i + 1} plan file">
                    <option value="" disabled>pick a plan</option>
                    {#if r.file && !files.includes(r.file)}<option value={r.file}>{r.file}</option>{/if}
                    {#each files as f (f)}<option value={f}>{f}</option>{/each}
                  </select>
                {:else}
                  <input
                    bind:value={r.file}
                    spellcheck="false"
                    class="mono"
                    placeholder="Plan file from the project folder (for example: PLAN.md)"
                  />
                  {#if files === "reading"}<span class="muted small">reading the project's plans…</span>{/if}
                  {#if Array.isArray(files) && !files.length}<span class="muted small"
                      >no plan found in this project</span
                    >{/if}
                {/if}
                <label class="check"
                  >Steps <input
                    bind:value={r.steps}
                    placeholder="all"
                    class="num"
                    aria-label="Steps, for example 2-4"
                  /></label
                >
                <label class="check"
                  >Budget $<input bind:value={r.budget} placeholder="none" inputmode="decimal" class="num" /></label
                >
                <label class="check"><input type="checkbox" bind:checked={r.check} /> check before the run</label>
              </div>
              <span class="muted small"
                >Started as the terminal starts it: with the agent, models and run rules of the project's last plan run
                on
                {place}.</span
              >
            {:else if r.kind === "screen"}
              <textarea
                bind:value={r.goal}
                rows="2"
                maxlength="8000"
                placeholder={r.offscreen
                  ? "What to do on web pages, in your words (for example: open the shop's orders page and tell me the new ones)"
                  : "What to do on the screen, in your words (for example: open the shop's orders page and read me the new ones)"}
              ></textarea>
              <div class="row">
                <label class="check"
                  >Where <select bind:value={r.offscreen} aria-label="Job {i + 1} where">
                    <option value={true}>In Jagnar's own browser (off-screen)</option>
                    <option value={false}>On my screen</option>
                  </select></label
                >
                <label class="check"
                  >Skill <select bind:value={r.skill} aria-label="Job {i + 1} skill">
                    <option value="">none</option>
                    {#if r.skill && !skillNames.includes(r.skill)}<option value={r.skill}>{r.skill}</option>{/if}
                    {#each skillNames as s (s)}<option value={s}>{s}</option>{/each}
                  </select></label
                >
              </div>
              {#if !r.skill}
                <textarea
                  bind:value={r.ownSteps}
                  rows="3"
                  maxlength="3600"
                  placeholder="This task's own steps (optional; only this task uses them, the voice does not)"
                ></textarea>
              {/if}
              <span class="muted small"
                >{#if r.offscreen}Off-screen it works on web pages in Jagnar's own browser, which keeps its own
                  sign-ins; it never waits for you: where it would ask (send, delete…), it stops and the report says
                  what it needs, unless the skill earned it.{:else}When it is due and you are using the computer, it
                  asks first in the Inbox: start now, in 10 minutes, or skip this time.{/if} Payments are always left to you.</span
              >
            {:else}
              <textarea
                bind:value={r.prompt}
                rows="3"
                maxlength="8000"
                placeholder="What the agent should do, in your words (it works alone under the run rules; real questions come to the Inbox, and your answer there lets it go on)"
              ></textarea>
              <label class="check"
                >Budget $<input bind:value={r.budget} placeholder="none" inputmode="decimal" class="num" /></label
              >
            {/if}
          </div>
        {/each}
        <div class="row">
          {#each [["command", "Command"], ["plan", "Plan"], ["agent", "Agent work"], ["screen", "On the screen"]] as [k, label] (k)}
            <button
              type="button"
              class="btn"
              onclick={() =>
                form &&
                (form.jobs = [
                  ...form.jobs,
                  blankJob(k as JobRow["kind"], k === "command" || k === "screen" ? "" : form.projectId),
                ])}><Plus size={13} /> {label}</button
            >
          {/each}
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

  {#snippet entry(t: Task)}
    <div class="entry" class:reminder={reminders} class:off={t.state !== "on"}>
      <div class="head">
        <strong>{t.title}</strong>
        <span class="muted">{whenText(t.schedule)}</span>
        {#if t.projectId && reminders}<span class="tag">{projectName(t.projectId)}</span>{/if}
        {#if t.from === "voice"}<span class="tag voice"><Mic size={10} /> by voice</span>{/if}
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
          {#if t.running}
            <IconButton label="Stop: the current job ends, the rest do not run" onclick={() => void tasks.stop(t.id)}
              ><Square size={13} /></IconButton
            >
          {:else}
            <IconButton label="Run now" onclick={() => void tasks.runNow(t.id)}><Play size={13} /></IconButton>
          {/if}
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
        <p class="body mono">{t.jobs.map(jobText).join("  →  ")}</p>
        {#if t.lastAt}
          <p class="body last" class:failed={t.lastOk === false}>
            Last run {clockText(t.lastAt)}: {lastText(t)}{t.lastText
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
  {/snippet}

  <!-- Reminders by day with a Done history, tasks by project (PLAN-VOICE-HANDS 29, owner 2026-12-22). -->
  {#if reminders}
    {#each reminderParts as part (part.id)}
      <h3 class="group" class:late={part.id === "overdue"}>
        {part.label} <span class="count">{part.items.length}</span>
      </h3>
      {#each part.items as t (t.id)}{@render entry(t)}{/each}
    {/each}
    {#if dayGroups.done.length}
      <details class="done">
        <summary>Done <span class="count">{dayGroups.done.length}</span></summary>
        {#each dayGroups.done as t (t.id)}{@render entry(t)}{/each}
      </details>
    {/if}
  {:else}
    {#each projectGroups as g (g.projectId ?? "")}
      <h3 class="group">
        {g.projectId ? projectName(g.projectId) : "Not in a project"} <span class="count">{g.items.length}</span>
      </h3>
      {#each g.items as t (t.id)}{@render entry(t)}{/each}
    {/each}
  {/if}
  {#if !shown.length && tasks.loaded && !form}
    <p class="muted">
      {ui.organiserProject !== "all"
        ? reminders
          ? "No reminders here. Pick All in the project filter to see every one."
          : "No tasks here. Pick All in the project filter to see every one."
        : reminders
          ? "No reminders yet."
          : "No tasks yet. For example: every 12 hours, check that the mail service on a server works."}
    </p>
  {/if}
  {#if !reminders}<SkillsPanel onnames={(n) => (skillNames = n)} />{/if}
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

  .job {
    display: grid;
    gap: 4px;
    padding: 4px 8px 6px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-card);
  }

  .job .row {
    margin: 0;
  }

  .n {
    color: var(--qx-text-muted);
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

  /* The day and project groups (PLAN-VOICE-HANDS 29). */
  h3.group {
    margin-top: var(--qx-space-4);
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.02em;
    text-transform: uppercase;
    color: var(--qx-text-secondary);
  }

  h3.group.late {
    color: var(--qx-status-failed);
  }

  .count {
    padding: 0 6px;
    border-radius: 8px;
    background: var(--qx-bg-raised);
    color: var(--qx-text-muted);
    font-size: 11px;
    font-weight: 500;
    letter-spacing: 0;
    text-transform: none;
  }

  details.done {
    margin-top: var(--qx-space-4);
  }

  details.done summary {
    margin-bottom: var(--qx-space-2);
    font-size: 12px;
    font-weight: 600;
    letter-spacing: 0.02em;
    text-transform: uppercase;
    color: var(--qx-text-secondary);
    cursor: pointer;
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
