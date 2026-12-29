<script lang="ts">
  /**
   * A plan's judge tab (PLAN-JUDGE-CHAT step 6): the judge-level lines of the plan (never a step's own work) and the
   * owner's chat with its judge. Works while the plan runs and after it ended. A judge question is the same Inbox
   * item here and in the Inbox: answered in either place, it is gone from both.
   */
  import { tick, untrack } from "svelte";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import Play from "@lucide/svelte/icons/play";
  import CircleCheck from "@lucide/svelte/icons/circle-check";
  import OctagonX from "@lucide/svelte/icons/octagon-x";
  import MessageCircleQuestionMark from "@lucide/svelte/icons/message-circle-question-mark";
  import Send from "@lucide/svelte/icons/send";
  import Bookmark from "@lucide/svelte/icons/bookmark";
  import GitBranch from "@lucide/svelte/icons/git-branch";
  import CircleQuestionMark from "@lucide/svelte/icons/circle-question-mark";
  import MessageCircle from "@lucide/svelte/icons/message-circle";
  import ArrowUp from "@lucide/svelte/icons/arrow-up";
  import { api, errorText } from "$lib/api";
  import { clockTime } from "$lib/agent/events";
  import { renderMarkdown } from "$lib/agent/markdown";
  import {
    EMPTY_LOG,
    lineLabel,
    lineText,
    lineTone,
    mergePage,
    openQuestion,
    type LineTone,
  } from "$lib/agent/judgeTimeline";
  import { inbox } from "$lib/stores/inbox.svelte";
  import { judgeTabs } from "$lib/stores/judgeTabs.svelte";
  import InboxQuestion from "./InboxQuestion.svelte";

  let { projectId, planId, title }: { projectId: string; planId: number; title: string } = $props();

  let log = $state(EMPTY_LOG);
  let error = $state("");
  let words = $state("");
  let sending = $state(false);
  /** The owner's words on their way (shown until the judge's lines come back). */
  let pending = $state("");
  let listEl: HTMLDivElement | undefined = $state();

  const ICONS: Record<LineTone, typeof Play> = {
    start: Play,
    done: CircleCheck,
    blocked: OctagonX,
    ask: MessageCircleQuestionMark,
    told: Send,
    rule: Bookmark,
    change: GitBranch,
    question: CircleQuestionMark,
    chat: MessageCircle,
  };

  const openItems = $derived(new Set(inbox.items.filter((i) => i.status === "open").map((i) => i.id)));

  // One read at a time; a refresh heard meanwhile reads once more after it.
  let reading = false;
  let again = false;
  async function read(): Promise<void> {
    if (reading) {
      again = true;
      return;
    }
    reading = true;
    const plan = planId;
    try {
      do {
        again = false;
        const page = await api.planRun.judgeTimeline(projectId, plan, log.lastId);
        if (plan !== planId) return;
        const near = atBottom();
        log = mergePage(log, page);
        error = "";
        if (near) await scrollDown();
      } while (again);
    } catch (e) {
      error = `The judge's lines could not be read (${errorText(e)}).`;
    } finally {
      reading = false;
    }
  }

  // A tab opened (or switched to another plan): read from the start.
  $effect(() => {
    void planId;
    void projectId;
    untrack(() => {
      log = EMPTY_LOG;
      error = "";
      void read().then(scrollDown);
    });
  });

  // The run watch heard a judge turn or the run moved: read what is new.
  $effect(() => {
    const t = judgeTabs.ticks[projectId];
    if (t) untrack(() => void read());
  });

  function atBottom(): boolean {
    if (!listEl) return true;
    return listEl.scrollHeight - listEl.scrollTop - listEl.clientHeight < 80;
  }

  async function scrollDown(): Promise<void> {
    await tick();
    if (listEl) listEl.scrollTop = listEl.scrollHeight;
  }

  async function send(e?: Event): Promise<void> {
    e?.preventDefault();
    const said = words.trim();
    if (!said || sending) return;
    sending = true;
    pending = said;
    words = "";
    error = "";
    await scrollDown();
    try {
      await api.planRun.judgeSay(projectId, planId, said);
      await read();
    } catch (err) {
      error = `The judge did not get that (${errorText(err)}).`;
      words = said;
    } finally {
      pending = "";
      sending = false;
      await scrollDown();
    }
  }

  function keys(e: KeyboardEvent): void {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing) void send(e);
  }

  function openLink(e: MouseEvent): void {
    const a = (e.target as HTMLElement).closest("a");
    if (!a) return;
    e.preventDefault();
    const href = a.getAttribute("href") ?? "";
    if (/^https?:\/\//.test(href)) void openUrl(href);
  }
</script>

<section class="judge-chat" aria-label={title}>
  <div class="lines" bind:this={listEl}>
    {#if !log.lines.length && !pending}
      <p class="empty">
        Nothing from the judge yet. Tell it a rule for the whole plan, ask how the plan goes, or say what a step at work
        should do.
      </p>
    {/if}
    {#each log.lines as line (line.id)}
      {#if line.kind === "chat" && line.state === "owner"}
        <div class="user">{line.text}<span class="time">{clockTime(line.at)}</span></div>
      {:else if line.kind === "chat"}
        <!-- Escaped first, then formatted (agent/markdown.ts): the text cannot add HTML of its own. -->
        <!-- eslint-disable-next-line svelte/no-at-html-tags -->
        <div class="text md" onclick={openLink} role="presentation">{@html renderMarkdown(line.text)}</div>
        <span class="time agent">{clockTime(line.at)}</span>
      {:else}
        {@const Icon = ICONS[lineTone(line)]}
        <div
          class="line {lineTone(line)}"
          class:saved={line.kind === "rule_saved" && line.state === "saved"}
          title={clockTime(line.at)}
        >
          <Icon size={12} />
          <span class="label">{lineLabel(line)}</span>
          <span class="what">{lineText(line)}</span>
        </div>
        {#if openQuestion(line, openItems)}
          {@const item = inbox.items.find((i) => i.id === line.itemId)}
          {#if item}<div class="card"><InboxQuestion {item} /></div>{/if}
        {/if}
      {/if}
    {/each}
    {#if pending}<div class="user waiting-reply">{pending}</div>{/if}
    {#if sending}<p class="thinking">The judge is reading…</p>{/if}
  </div>
  {#if error}<p class="error" role="alert">{error}</p>{/if}
  <form class="composer" onsubmit={send}>
    <textarea
      rows="2"
      placeholder="Talk to the judge: a rule for this plan, words for a step at work, a change to the plan"
      aria-label="Message to the judge"
      bind:value={words}
      onkeydown={keys}></textarea>
    <div class="actions">
      <button type="submit" class="send" disabled={!words.trim() || sending} aria-label="Send" title="Send">
        <ArrowUp size={14} />
      </button>
    </div>
  </form>
</section>

<style>
  .judge-chat {
    height: 100%;
    display: flex;
    flex-direction: column;
    background: var(--qx-bg-panel);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-panel);
    min-height: 0;
  }

  .lines {
    flex: 1;
    min-height: 0;
    overflow-y: auto;
    display: flex;
    flex-direction: column;
    gap: var(--qx-space-2);
    padding: var(--qx-space-3);
    user-select: text;
  }

  .empty,
  .thinking {
    color: var(--qx-text-muted);
    font-size: var(--qx-text-small);
    margin: 0;
  }

  .user {
    align-self: flex-end;
    max-width: 85%;
    padding: var(--qx-space-2) var(--qx-space-3);
    border-radius: var(--qx-radius-card);
    background: var(--qx-bg-raised);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  .user.waiting-reply {
    opacity: 0.7;
  }

  .text {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
    line-height: 1.55;
  }

  .text.md {
    white-space: normal;
  }

  .text.md :global(p) {
    margin: 0 0 var(--qx-space-1);
  }

  .time {
    display: block;
    margin-top: 2px;
    color: var(--qx-text-muted);
    font-size: 10px;
    text-align: right;
    white-space: nowrap;
  }

  .time.agent {
    margin-top: calc(-1 * var(--qx-space-2));
    text-align: left;
  }

  .line {
    display: flex;
    align-items: baseline;
    gap: var(--qx-space-1);
    font-size: var(--qx-text-small);
    color: var(--qx-text-secondary);
    overflow-wrap: anywhere;
  }

  .line :global(svg) {
    flex: none;
    align-self: center;
    color: var(--qx-text-muted);
  }

  .line .label {
    flex: none;
    font-weight: 600;
    color: var(--qx-text);
  }

  .line .what {
    min-width: 0;
  }

  .line.blocked :global(svg),
  .line.question :global(svg) {
    color: var(--qx-status-waiting);
  }

  .line.done :global(svg) {
    color: var(--qx-status-done);
  }

  .line.saved {
    padding: var(--qx-space-1) var(--qx-space-2);
    border-left: 3px solid var(--qx-accent);
    border-radius: var(--qx-radius-input);
    background: color-mix(in srgb, var(--qx-accent) 10%, transparent);
  }

  .line.saved .label {
    display: none;
  }

  .line.saved .what {
    color: var(--qx-text);
  }

  .line.saved :global(svg) {
    color: var(--qx-accent);
  }

  .card {
    margin-left: var(--qx-space-3);
  }

  .error {
    margin: 0 var(--qx-space-2) var(--qx-space-1);
    color: var(--qx-status-failed);
    font-size: var(--qx-text-small);
  }

  .composer {
    position: relative;
    margin: 0 var(--qx-space-2) var(--qx-space-2);
    padding: var(--qx-space-2) var(--qx-space-2) var(--qx-space-1);
    background: var(--qx-bg-raised);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-input);
  }

  .composer:focus-within {
    border-color: color-mix(in srgb, var(--qx-accent) 55%, var(--qx-border));
  }

  textarea {
    width: 100%;
    padding: var(--qx-space-1);
    border: 0;
    background: transparent;
    color: var(--qx-text);
    font: inherit;
    resize: none;
    outline: none;
    user-select: text;
  }

  textarea::placeholder {
    color: var(--qx-text-muted);
  }

  .actions {
    display: flex;
    justify-content: flex-end;
  }

  .send {
    display: inline-flex;
    align-items: center;
    justify-content: center;
    width: 26px;
    height: 26px;
    border: 0;
    border-radius: 50%;
    background: var(--qx-text);
    color: var(--qx-bg-window);
    cursor: pointer;
  }

  .send:disabled {
    background: var(--qx-border);
    cursor: default;
  }
</style>
