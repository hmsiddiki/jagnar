<script lang="ts">
  /**
   * The run screen's questions (PLAN-MOBILE step 13, the window's side): a bubble over the plan view while a run of
   * this project waits for the owner. It pulses once when a question comes, moves to the other side with a
   * double-click, and opens to a sheet over most of the view where the question is answered with its card. Collapsed,
   * the run is seen again and typed words stay (the cards stay mounted). Once a question is settled the sheet says so,
   * closes, and the bubble slides away when nothing else waits.
   */
  import Bubble from "@lucide/svelte/icons/message-circle-question-mark";
  import ChevronDown from "@lucide/svelte/icons/chevron-down";
  import ChevronLeft from "@lucide/svelte/icons/chevron-left";
  import ChevronRight from "@lucide/svelte/icons/chevron-right";
  import { inbox } from "$lib/stores/inbox.svelte";
  import { questions } from "$lib/stores/questions.svelte";
  import { v2Form } from "$lib/plan/v2Card";
  import { newcomers, questionKey, runQuestions, shownIndex } from "$lib/plan/runQuestions";
  import V2Card from "./V2Card.svelte";

  let { projectId }: { projectId: string } = $props();

  const items = $derived(runQuestions(inbox.items, projectId));
  let open = $state(false);
  let left = $state(false);
  let at = $state<string | null>(null);
  let settled = $state<string | null>(null);
  let pulse = $state(false);
  let seen = new Set<string>();
  let closing: ReturnType<typeof setTimeout> | undefined;

  const shown = $derived(shownIndex(items, at));
  const visible = $derived(items.length > 0 && !open);
  const sheet = $derived(open && (items.length > 0 || settled !== null));

  // A new question pulses the bubble once.
  $effect(() => {
    const r = newcomers(seen, items);
    seen = r.seen;
    if (!r.pulse) return;
    pulse = false;
    requestAnimationFrame(() => (pulse = true));
  });

  // A waiting line clicked: the sheet opens at its question.
  $effect(() => {
    const w = questions.wanted;
    if (w === null || !items.some((i) => questionKey(i) === w)) return;
    questions.wanted = null;
    at = w;
    settled = null;
    open = true;
  });

  $effect(() => () => clearTimeout(closing));

  function done(text: string) {
    clearTimeout(closing);
    settled = text || "Done.";
    closing = setTimeout(() => {
      settled = null;
      open = false;
      at = null;
    }, 1600);
  }

  const go = (n: number) => (at = questionKey(items[n]));

  function keydown(e: KeyboardEvent) {
    if (!sheet) return;
    if (e.key === "Escape") open = false;
  }
</script>

<svelte:window onkeydown={keydown} />

<!-- Kept mounted while collapsed (only hidden), so the cards keep their typed words. -->
{#if items.length > 0 || settled !== null}
  <div class="sheet" class:closed={!sheet} role="dialog" aria-label="Questions of the run" aria-hidden={!sheet}>
    <div class="head">
      <strong
        >{settled !== null || items.length < 2 ? "Waiting for you" : `Question ${shown + 1} of ${items.length}`}</strong
      >
      {#if settled === null && items.length > 1}
        <button type="button" title="Earlier question" disabled={shown === 0} onclick={() => go(shown - 1)}
          ><ChevronLeft size={15} /></button
        >
        <button type="button" title="Next question" disabled={shown >= items.length - 1} onclick={() => go(shown + 1)}
          ><ChevronRight size={15} /></button
        >
      {/if}
      <button type="button" title="Back to the run (Esc)" onclick={() => (open = false)}
        ><ChevronDown size={15} /></button
      >
    </div>
    <div class="body">
      {#if settled !== null}
        <p class="settled">{settled}</p>
      {:else}
        {#each items as item, i (questionKey(item))}
          {@const form = v2Form(item)}
          <div hidden={i !== shown}>
            <h4>{item.title}</h4>
            {#if form}<V2Card {item} {form} onsettled={done} />{/if}
          </div>
        {/each}
      {/if}
    </div>
  </div>
{/if}

<button
  type="button"
  class="bubble"
  class:left
  class:gone={!visible}
  class:pulse
  tabindex={visible ? 0 : -1}
  aria-hidden={!visible}
  title="{items.length === 1
    ? 'A question is waiting'
    : `${items.length} questions are waiting`} (double-click: other side)"
  onclick={() => {
    settled = null;
    open = true;
  }}
  ondblclick={() => (left = !left)}
  onanimationend={() => (pulse = false)}
>
  <Bubble size={22} />
  {#if items.length > 1}<span class="count">{items.length}</span>{/if}
</button>

<style>
  .bubble {
    position: absolute;
    right: var(--qx-space-4);
    bottom: var(--qx-space-4);
    z-index: 20;
    width: 48px;
    height: 48px;
    display: grid;
    place-items: center;
    border: none;
    border-radius: 50%;
    background: var(--qx-accent);
    color: #fff;
    box-shadow: 0 4px 14px rgb(0 0 0 / 30%);
    cursor: pointer;
    transition:
      transform 300ms ease,
      opacity 300ms ease;
  }
  .bubble.left {
    right: auto;
    left: var(--qx-space-4);
  }
  .bubble.gone {
    opacity: 0;
    pointer-events: none;
    transform: translateX(160%);
  }
  .bubble.left.gone {
    transform: translateX(-160%);
  }
  .bubble.pulse {
    animation: pulse 900ms ease-out 1;
  }
  @keyframes pulse {
    30% {
      transform: scale(1.25);
    }
    100% {
      transform: scale(1);
    }
  }
  .count {
    position: absolute;
    top: -4px;
    right: -4px;
    min-width: 18px;
    height: 18px;
    padding: 0 4px;
    box-sizing: border-box;
    border-radius: 9px;
    background: var(--qx-status-failed, #d33);
    color: #fff;
    font-size: 11px;
    line-height: 18px;
    text-align: center;
  }
  .sheet {
    position: absolute;
    left: 0;
    right: 0;
    bottom: 0;
    height: 70%;
    z-index: 21;
    display: flex;
    flex-direction: column;
    background: var(--qx-bg-window);
    border-top: 1px solid var(--qx-border);
    border-radius: 12px 12px 0 0;
    box-shadow: 0 -6px 20px rgb(0 0 0 / 25%);
    animation: rise 200ms ease-out;
  }
  .sheet.closed {
    display: none;
  }
  @keyframes rise {
    from {
      transform: translateY(30%);
      opacity: 0;
    }
  }
  .head {
    display: flex;
    align-items: center;
    gap: var(--qx-space-1);
    padding: var(--qx-space-2) var(--qx-space-3);
    border-bottom: 1px solid var(--qx-border);
  }
  .head strong {
    flex: 1;
  }
  .head button {
    display: grid;
    place-items: center;
    padding: 2px 4px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: transparent;
    color: inherit;
    cursor: pointer;
  }
  .head button:disabled {
    opacity: 0.4;
    cursor: default;
  }
  .body {
    flex: 1;
    min-height: 0;
    overflow: auto;
    padding: var(--qx-space-3);
  }
  .body h4 {
    margin: 0 0 var(--qx-space-2);
  }
  .body :global(.question) {
    margin-left: 0;
  }
  .settled {
    margin-top: var(--qx-space-6);
    text-align: center;
    color: var(--qx-text-secondary);
  }
</style>
