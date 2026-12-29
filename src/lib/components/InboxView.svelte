<script lang="ts">
  import PlainText from "./PlainText.svelte";
  /**
   * The Inbox (24f, 15f): sessions waiting for the user, plan run reports, sign-ins to renew, newer knowledge. The one
   * screen shared by all machines (24z3 C2): every machine's items with its name, a filter by machine, answers sent to
   * the machine that asked; only opening a step or plan switches to that machine. A machine not connected shows its
   * items as they were, marked "not connected", with nothing to press.
   */
  import { onMount } from "svelte";
  import { agent } from "$lib/stores/agent.svelte";
  import {
    answeredLine,
    inbox,
    isOpenQuestion,
    isOpenReminder,
    isOpenReview,
    type InboxItem,
  } from "$lib/stores/inbox.svelte";
  import InboxQuestion from "./InboxQuestion.svelte";
  import { projects } from "$lib/stores/projects.svelte";
  import { ui } from "$lib/stores/ui.svelte";
  import { layout } from "$lib/layout/layout.svelte";
  import { ago } from "$lib/stores/git.svelte";
  import { masters, displayName } from "$lib/stores/masters.svelte";
  import { switcher } from "$lib/stores/switcher.svelte";
  import { pick } from "$lib/stores/machines";
  import { windows } from "$lib/stores/windows.svelte";
  import { judgeTabs } from "$lib/stores/judgeTabs.svelte";
  import { judgeTabOf } from "$lib/agent/judgeTabs";

  /** Which machines' items show: "all", "" (This PC) or a master's id. */
  let only = $state("all");
  /** With paired masters, each item names its machine and the filter shows. */
  let several = $derived(masters.list.length > 0);
  /** The filter's machine is gone from the list: all show again. */
  let filter = $derived(only === "all" || only === "" || masters.find(only) !== undefined ? only : "all");
  const mine = (i: InboxItem) => filter === "all" || (i.master ?? "") === filter;

  /** The machine's name as shown in the switcher ("This PC" for this computer's own). */
  function machineOf(i: InboxItem): { name: string; color?: string } {
    if (!i.master) return { name: "This PC" };
    const m = i.master ? masters.find(i.master) : undefined;
    return m ? { name: displayName(m), color: m.color || undefined } : { name: i.master };
  }

  // Sessions waiting are the shown machine's own (its chats); they show with it or with "all".
  let waiting = $derived(
    filter === "all" || filter === (switcher.shown ?? "") ? agent.sessions.filter((s) => s.status === "waiting") : [],
  );
  // T2: reminders that came stand apart, highlighted, above the questions.
  let reminders = $derived(inbox.items.filter((i) => isOpenReminder(i) && mine(i)));
  let questions = $derived(inbox.items.filter((i) => isOpenQuestion(i) && !isOpenReminder(i) && mine(i)));
  // Y6 (y9-5): a plan's review list waits for nobody: its own heading, answered the same way.
  let toLook = $derived(inbox.items.filter((i) => isOpenReview(i) && mine(i)));
  let happened = $derived(inbox.items.filter((i) => !isOpenQuestion(i) && !isOpenReview(i) && mine(i)));

  /** How an answered or closed question ended, in a few words. */
  const outcome = answeredLine;

  const KIND: Record<InboxItem["kind"], string> = {
    run: "Plan run",
    "sign-in": "Sign-in",
    knowledge: "Knowledge",
    chats: "Chats",
    drafts: "Unsaved text",
    reminder: "Reminder",
    task: "Task",
  };

  async function open(item: InboxItem) {
    if (item.offline) return;
    inbox.markRead(item.id);
    ui.inboxOpen = false;
    if (!item.open) return;
    // Its step or plan is on the machine that has the item: that machine is shown first. A window of its own
    // (24z3 step 4) comes forward instead, at the item, and this window stays as it is.
    const machine = item.master ?? null;
    const other = machine !== switcher.shown ? windows.windowOfMachine(machine) : null;
    if (other) return windows.openInboxIn(other, item.id);
    if (machine !== switcher.shown) await pick(machine, projects.persist);
    // A judge question (PLAN-JUDGE-CHAT 6) opens its plan's judge tab beside the Plan screen.
    const judge = judgeTabOf(item);
    if (judge) {
      if (projects.current?.id !== judge.projectId) projects.select(judge.projectId);
      if (!layout.state.agentVisible) layout.toggleAgent();
      judgeTabs.open(judge.projectId, judge.planId, judge.title);
    }
    if (item.open.projectId && projects.current?.id !== item.open.projectId) projects.select(item.open.projectId);
    if (!layout.state.workVisible) layout.toggleWork();
    ui.show(item.open.view);
  }

  function openSession(id: string) {
    ui.inboxOpen = false;
    if (projects.current) judgeTabs.chat(projects.current.id);
    if (!layout.state.agentVisible) layout.toggleAgent();
    agent.select(id);
  }

  // A clicked desktop notification opened the Inbox at its item: brought into view and marked for a moment.
  let root: HTMLDivElement | undefined = $state();
  $effect(() => {
    const id = ui.inboxFocus;
    if (!id || !root) return;
    void inbox.items.length;
    const el = root.querySelector(`[data-id="${CSS.escape(id)}"]`);
    el?.scrollIntoView({ block: "nearest" });
    const t = setTimeout(() => {
      if (ui.inboxFocus === id) ui.inboxFocus = null;
    }, 4000);
    return () => clearTimeout(t);
  });

  // What is on screen counts as seen once the user has looked for a moment.
  onMount(() => {
    const t = setTimeout(() => inbox.markRead(), 4000);
    return () => clearTimeout(t);
  });
</script>

<div class="inbox" bind:this={root}>
  <header>
    <h2>Inbox</h2>
    {#if several}
      <select class="only" aria-label="Machines" bind:value={only}>
        <option value="all">All machines</option>
        <option value="">This PC</option>
        {#each masters.tree as { m } (m.id)}<option value={m.id}>{masters.route(m.id)}</option>{/each}
      </select>
    {/if}
    {#if happened.some((i) => !i.offline)}
      <button type="button" class="link" onclick={() => inbox.clear(filter === "all" ? undefined : filter || null)}
        >Clear all</button
      >
    {/if}
  </header>

  {#if reminders.length}
    <h3>Reminders</h3>
    {#each reminders as item (item.id)}
      <div
        class="item unread reminder"
        class:offline={item.offline}
        data-id={item.id}
        class:focus={ui.inboxFocus === item.id}
      >
        <div class="line">
          <span class="kind">{KIND[item.kind]}</span>
          <strong class="title">{item.title}</strong>
          <span class="muted small when">{ago(Math.floor(item.at / 1000))}</span>
        </div>
        {#if several}{@const m = machineOf(item)}
          <div class="machine">
            <span class="dot" style:background={m.color}></span>{m.name}
          </div>{/if}
        {#if item.offline}
          <p class="text gone">{machineOf(item).name} is not connected. Answer it once it is back.</p>
        {:else}
          <InboxQuestion {item} onopen={open} />
        {/if}
      </div>
    {/each}
  {/if}

  {#if questions.length}
    <h3>Needs your answer</h3>
    {#each questions as item (item.id)}
      <div class="item unread" class:offline={item.offline} data-id={item.id} class:focus={ui.inboxFocus === item.id}>
        <div class="line">
          <span class="kind">{KIND[item.kind]}</span>
          <strong class="title">{item.title}</strong>
          <span class="muted small when">{ago(Math.floor(item.at / 1000))}</span>
        </div>
        {#if several}{@const m = machineOf(item)}
          <div class="machine">
            <span class="dot" style:background={m.color}></span>{m.name}
          </div>{/if}
        {#if item.offline}
          {#if item.text}<p class="text"><PlainText text={item.text} /></p>{/if}
          <p class="text gone">{machineOf(item).name} is not connected. Answer it once it is back.</p>
        {:else}
          <InboxQuestion {item} onopen={open} />
        {/if}
      </div>
    {/each}
  {/if}

  {#if toLook.length}
    <h3>To look at <span class="muted small">(the run went on; nothing waits)</span></h3>
    {#each toLook as item (item.id)}
      <div class="item" class:unread={!item.read} class:offline={item.offline} data-id={item.id}>
        <div class="line">
          <span class="kind">{KIND[item.kind]}</span>
          <strong class="title">{item.title}</strong>
          <span class="muted small when">{ago(Math.floor(item.at / 1000))}</span>
        </div>
        {#if item.offline}
          {#if item.text}<p class="text"><PlainText text={item.text} /></p>{/if}
          <p class="text gone">{machineOf(item).name} is not connected.</p>
        {:else}
          <InboxQuestion {item} onopen={open} />
        {/if}
      </div>
    {/each}
  {/if}

  {#if waiting.length}
    <h3>Waiting for you</h3>
    {#each waiting as s (s.id)}
      <button type="button" class="row" onclick={() => openSession(s.id)}>
        <span class="kind">Session</span>
        <span class="title">{s.title}</span>
        <span class="muted small">needs your approval</span>
      </button>
    {/each}
  {/if}

  {#if happened.length}
    <h3>What happened</h3>
    {#each happened as item (item.id)}
      <div
        class="item"
        class:unread={!item.read && !item.offline}
        class:offline={item.offline}
        data-id={item.id}
        class:focus={ui.inboxFocus === item.id}
      >
        <div class="line">
          <span class="kind">{KIND[item.kind]}</span>
          <strong class="title">{item.title}</strong>
          <span class="muted small when">{ago(Math.floor(item.at / 1000))}</span>
        </div>
        {#if several}{@const m = machineOf(item)}
          <div class="machine">
            <span class="dot" style:background={m.color}></span>{m.name}
          </div>{/if}
        {#if item.text}<p class="text"><PlainText text={item.text} /></p>{/if}
        {#if item.type === "answer"}<p class="text">{outcome(item)}</p>{/if}
        {#if item.offline}
          <p class="text gone">{machineOf(item).name} is not connected.</p>
        {:else}
          <div class="actions">
            {#if item.open}<button type="button" class="btn" onclick={() => open(item)}
                >{item.open.label || (judgeTabOf(item) ? "Open judge" : "Open")}</button
              >{/if}
            <button type="button" class="link" onclick={() => inbox.remove(item.id)}>Remove</button>
          </div>
        {/if}
      </div>
    {/each}
  {:else if !waiting.length && !questions.length && !toLook.length}
    <p class="muted">
      Nothing here. Questions a plan run waits on, run reports, sign-ins that need renewing and newer knowledge show up
      here.
    </p>
  {/if}
</div>

<style>
  .inbox {
    padding: 12px 14px;
    font-size: 12.5px;
  }

  header {
    display: flex;
    align-items: baseline;
    gap: 12px;
  }

  h2 {
    margin: 0 0 8px;
    font-size: 16px;
  }

  h3 {
    margin: 14px 0 6px;
    font-size: 12px;
    color: var(--qx-text-secondary);
    font-weight: 600;
  }

  .row,
  .item {
    display: block;
    width: 100%;
    text-align: left;
    padding: 8px 10px;
    margin-bottom: 6px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-card, 8px);
    background: var(--qx-bg-raised);
    color: inherit;
    font: inherit;
  }

  .row {
    display: flex;
    gap: 8px;
    align-items: baseline;
    cursor: pointer;
  }

  .item.unread {
    border-color: var(--qx-accent);
  }

  /* T2: a reminder that came is shown highlighted. */
  .item.reminder {
    border-color: var(--qx-status-waiting);
    border-left-width: 3px;
    background: color-mix(in srgb, var(--qx-status-waiting) 10%, var(--qx-bg-raised));
  }

  .item.focus {
    border-color: var(--qx-accent);
    box-shadow: 0 0 0 2px color-mix(in srgb, var(--qx-accent) 45%, transparent);
  }

  .line {
    display: flex;
    gap: 8px;
    align-items: baseline;
  }

  /* A long machine name never pushes "Clear all" out of the narrow popup. */
  .only {
    min-width: 0;
    margin-left: auto;
    font: inherit;
    font-size: 11.5px;
    padding: 2px 6px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: var(--qx-bg-window);
    color: inherit;
  }

  .machine {
    display: flex;
    align-items: center;
    gap: 5px;
    margin: 2px 0 0 70px;
    font-size: 11px;
    color: var(--qx-text-secondary);
  }

  .dot {
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--qx-text-secondary);
  }

  .item.offline {
    opacity: 0.6;
  }

  .gone {
    font-style: italic;
  }

  .kind {
    font-size: 11px;
    color: var(--qx-text-secondary);
    min-width: 62px;
  }

  .when {
    margin-left: auto;
    white-space: nowrap;
  }

  .text {
    margin: 4px 0 0 70px;
    color: var(--qx-text-secondary);
    white-space: pre-wrap;
  }

  .actions {
    display: flex;
    gap: 10px;
    margin: 6px 0 0 70px;
    align-items: center;
  }

  .muted {
    color: var(--qx-text-secondary);
  }

  .small {
    font-size: 11px;
  }

  .btn {
    padding: 3px 10px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  .link {
    border: none;
    background: none;
    padding: 0;
    color: var(--qx-accent);
    font: inherit;
    white-space: nowrap;
    cursor: pointer;
  }
</style>
