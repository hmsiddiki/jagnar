<script lang="ts">
  /**
   * Runner v2's card in the Inbox and on the run screen (PLAN-RUNNER-V2 step 29b): a blocker answered with what it
   * offers (a picked answer becomes its card, the confirm applies it, a secret goes to the credential store only), or
   * a plan change confirmed or left. Typed words are read by their meaning on the master. The first answer anywhere
   * counts; a settled card leaves the Inbox by itself. A blocker's words and "Do it here" go to its chat (step 29c),
   * and an answer that grants the screen starts the chat's attempt on the screen by itself.
   */
  import PlainText from "./PlainText.svelte";
  import { inbox, type InboxItem } from "$lib/stores/inbox.svelte";
  import {
    v2Args,
    v2ChatAfter,
    v2ChatArgs,
    v2Project,
    v2Settled,
    v2WordsAct,
    type V2Act,
    type V2ChatAsk,
    type V2Form,
  } from "$lib/plan/v2Card";

  let {
    item,
    form,
    onopen,
    onsettled,
  }: {
    item: InboxItem;
    form: V2Form;
    onopen?: (item: InboxItem) => void;
    /** The answer settled the card (the run screen's question sheet closes then). */
    onsettled?: (text: string) => void;
  } = $props();

  let words = $state("");
  let secret = $state("");
  let busy = $state(false);
  let note = $state("");
  let failed = $state("");

  const projectId = $derived(v2Project(item));
  const waiting = $derived(!!form.card);

  async function act(a: V2Act, extra: { index?: number; value?: string; words?: string } = {}) {
    if (busy) return;
    busy = true;
    failed = "";
    try {
      const r = await inbox.answerV2(item, v2Args(projectId, form, a, extra));
      if (r === null) failed = "Its computer is not connected now.";
      else {
        note = r.text;
        if (a === "secret") secret = "";
        if (v2Settled(r) || a === "reply" || a === "say") words = "";
        const next = v2ChatAfter(r);
        if (next) await chat(next);
        if (v2Settled(r)) onsettled?.(note);
      }
    } catch (e) {
      failed = String(e);
    }
    busy = false;
  }

  /** The blocker's chat: the owner's words, or the step done here. */
  async function chat(ask: V2ChatAsk) {
    if (form.type !== "blocker") return;
    const r = await inbox.chatV2(item, v2ChatArgs(projectId, form, ask));
    if (r === null) failed = "Its computer is not connected now.";
    else {
      note = note && ask.screen ? `${note}\n${r.text}` : r.text;
      if (ask.words) words = "";
      if (!ask.screen && v2Settled(r)) onsettled?.(note);
    }
  }

  async function talk(ask: V2ChatAsk) {
    if (busy) return;
    busy = true;
    failed = "";
    try {
      await chat(ask);
    } catch (e) {
      failed = String(e);
    }
    busy = false;
  }

  function send() {
    const w = words.trim();
    if (!w) return;
    if (form.type === "blocker") void talk({ words: w });
    else void act(v2WordsAct(form), { words: w });
  }

  function keydown(e: KeyboardEvent) {
    if (e.key === "Enter" && !e.shiftKey && !e.isComposing && words.trim()) {
      e.preventDefault();
      send();
    }
  }
</script>

<div class="question">
  {#if item.text}<p class="why"><PlainText text={item.text} /></p>{/if}
  {#if form.type === "blocker" && form.secret}
    <form
      class="secret"
      onsubmit={(e) => {
        e.preventDefault();
        if (secret) void act("secret", { value: secret });
      }}
    >
      <input
        type="password"
        autocomplete="off"
        aria-label={form.secret}
        placeholder={form.secret}
        bind:value={secret}
        disabled={busy}
      />
      <button type="submit" class="primary" disabled={busy || !secret}>Keep it</button>
    </form>
    <p class="hint">It goes to this computer's credential store only, never into a chat or a log.</p>
  {/if}
  {#if note}<p class="note"><PlainText text={note} /></p>{/if}
  <textarea
    rows="2"
    aria-label="Your answer"
    placeholder={form.type === "blocker" ? "Or say it in your own words" : "Or say what to change in it"}
    bind:value={words}
    disabled={busy}
    onkeydown={keydown}
    title="Enter sends, Shift+Enter starts a new line"></textarea>
  <div class="choices">
    {#if words.trim()}
      <button type="button" class="primary" disabled={busy} onclick={send}>Send</button>
    {/if}
    {#if waiting || form.type === "plan_change"}
      <button type="button" class:primary={!words.trim()} disabled={busy} onclick={() => act("confirm")}>Confirm</button
      >
    {/if}
    {#if form.type === "plan_change"}
      <button type="button" disabled={busy} onclick={() => act("leave")}>Leave the plan as it is</button>
    {:else}
      {#each form.answers as a, i (i)}
        {#if !(form.secret && i === 0)}
          <button type="button" disabled={busy} onclick={() => act("choose", { index: i, value: words.trim() })}
            >{a}</button
          >
        {/if}
      {/each}
      <button
        type="button"
        disabled={busy}
        title="The step's chat works on it here, as the step's next attempt"
        onclick={() => talk({ doHere: true, words: words.trim() })}>Do it here</button
      >
    {/if}
    {#if item.open && onopen}
      <button type="button" class="link" onclick={() => onopen?.(item)}>{item.open.label}</button>
    {/if}
  </div>
  {#if failed}<p class="late">{failed}</p>{/if}
</div>

<style>
  .question {
    margin: 4px 0 0 70px;
  }

  .why,
  .note,
  .hint,
  .late {
    margin: 0 0 6px;
    color: var(--qx-text-secondary);
    white-space: pre-wrap;
  }

  .late {
    color: var(--qx-status-waiting);
  }

  textarea,
  input {
    display: block;
    resize: vertical;
    width: 100%;
    box-sizing: border-box;
    padding: 4px 8px;
    margin-bottom: 6px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: var(--qx-bg-window);
    color: inherit;
    font: inherit;
  }

  .secret {
    display: flex;
    gap: 8px;
  }

  .secret input {
    margin: 0;
  }

  .choices {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
    margin-bottom: 6px;
  }

  button {
    padding: 3px 10px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }

  button.primary {
    background: var(--qx-accent);
    border-color: var(--qx-accent);
    color: #fff;
  }

  button.link {
    border: none;
    padding: 0;
    color: var(--qx-accent);
  }

  button:disabled {
    opacity: 0.6;
    cursor: default;
  }
</style>
