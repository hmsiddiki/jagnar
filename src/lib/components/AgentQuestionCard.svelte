<script lang="ts">
  // An agent's question card (its AskUserQuestion tool): each question in words, its options to pick from (with what
  // each means), and room to answer in the user's own words, as long as needed, with or without a pick.
  import MessageCircleQuestion from "@lucide/svelte/icons/message-circle-question";
  import type { Question } from "$lib/agent/events";

  let {
    questions,
    status,
    answers = {},
    ended = false,
    onanswer,
    onskip,
  }: {
    questions: Question[];
    status: "pending" | "allowed" | "refused" | "stopped";
    answers?: Record<string, string>;
    /** Its agent ended before it was answered: answering starts the agent again. */
    ended?: boolean;
    onanswer: (answers: Record<string, string>) => void;
    /** "Not now"; none hides it (the Inbox: the card stays there until answered). */
    onskip?: () => void;
  } = $props();

  let picked = $state<string[][]>([]);
  let own = $state<string[]>([]);

  const pickedOf = (i: number) => picked[i] ?? [];

  function pick(i: number, q: Question, label: string) {
    const now = pickedOf(i);
    const next = q.multiSelect
      ? now.includes(label)
        ? now.filter((l) => l !== label)
        : [...now, label]
      : now.includes(label)
        ? []
        : [label];
    picked[i] = next;
  }

  /** One question's answer: the picked options, then the user's own words. */
  function answerOf(i: number): string {
    const p = pickedOf(i).join(", ");
    const t = (own[i] ?? "").trim();
    return p && t ? `${p}. ${t}` : p || t;
  }

  const ready = $derived(questions.some((_, i) => answerOf(i)));

  function send() {
    if (!ready) return;
    const out: Record<string, string> = {};
    questions.forEach((q, i) => (out[q.question] = answerOf(i) || "(no answer)"));
    onanswer(out);
  }
</script>

<div class="card {status}">
  <div class="head">
    <MessageCircleQuestion size={15} />
    <strong>{questions.length === 1 ? "A question for you" : `${questions.length} questions for you`}</strong>
  </div>
  {#if ended && status === "pending"}
    <p class="ended">The agent ended — answering starts it again.</p>
  {/if}
  {#each questions as q, i (q.question)}
    <div class="q">
      {#if q.header}<span class="chip">{q.header}</span>{/if}
      <p class="text">{q.question}</p>
      {#if status === "pending"}
        {#if q.options.length}
          <div class="options" role="group" aria-label={q.question}>
            {#each q.options as o (o.label)}
              <button
                type="button"
                class="option"
                class:on={pickedOf(i).includes(o.label)}
                aria-pressed={pickedOf(i).includes(o.label)}
                onclick={() => pick(i, q, o.label)}
              >
                <span class="label">{o.label}</span>
                {#if o.description}<span class="desc">{o.description}</span>{/if}
              </button>
            {/each}
          </div>
        {/if}
        <textarea
          rows="2"
          placeholder={q.options.length
            ? "Your own answer, or more about your pick (as long as you need)"
            : "Your answer (as long as you need)"}
          bind:value={own[i]}
          onkeydown={(e) => {
            if (e.key === "Enter" && (e.metaKey || e.ctrlKey)) {
              e.preventDefault();
              send();
            }
          }}></textarea>
      {:else if answers[q.question]}
        <p class="answer">{answers[q.question]}</p>
      {/if}
    </div>
  {/each}
  {#if status === "pending"}
    <div class="actions">
      <button type="button" class="send" disabled={!ready} onclick={send} title="Send (Ctrl or Cmd + Enter)"
        >Send answer</button
      >
      {#if onskip}<button type="button" class="skip" onclick={onskip}>Not now</button>{/if}
    </div>
  {:else if status !== "allowed"}
    <div class="decision">{status === "stopped" ? "Stopped by you, not answered" : "Not answered"}</div>
  {/if}
</div>

<style>
  .ended {
    margin: var(--qx-space-1) 0 0;
    color: var(--qx-text-secondary);
    font-size: 0.85em;
  }

  .card {
    padding: var(--qx-space-3);
    border: 1px solid color-mix(in srgb, var(--qx-status-waiting) 45%, var(--qx-border));
    border-radius: var(--qx-radius-card);
    background: color-mix(in srgb, var(--qx-status-waiting) 7%, var(--qx-bg-panel));
  }

  .card:not(.pending) {
    border-color: var(--qx-border);
    background: var(--qx-bg-panel);
  }

  .head {
    display: flex;
    align-items: center;
    gap: var(--qx-space-2);
    color: var(--qx-status-waiting);
  }

  .head strong {
    color: var(--qx-text);
  }

  .q {
    margin-top: var(--qx-space-3);
  }

  .chip {
    display: inline-block;
    padding: 1px 8px;
    border-radius: 999px;
    background: var(--qx-bg-raised);
    color: var(--qx-text-secondary);
    font-size: 11px;
  }

  .text {
    margin: 6px 0;
    color: var(--qx-text);
    white-space: pre-wrap;
  }

  .options {
    display: flex;
    flex-direction: column;
    gap: 6px;
    margin-bottom: 6px;
  }

  .option {
    display: flex;
    flex-direction: column;
    gap: 2px;
    padding: 6px 10px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: transparent;
    color: var(--qx-text);
    font: inherit;
    text-align: left;
    cursor: pointer;
  }

  .option:hover {
    background: var(--qx-bg-raised);
  }

  .option.on {
    border-color: var(--qx-accent);
    background: color-mix(in srgb, var(--qx-accent) 12%, transparent);
  }

  .label {
    font-size: 13px;
  }

  .desc {
    color: var(--qx-text-secondary);
    font-size: 12px;
  }

  textarea {
    box-sizing: border-box;
    width: 100%;
    min-height: 44px;
    padding: 6px 8px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: var(--qx-bg-window);
    color: var(--qx-text);
    font: inherit;
    font-size: 13px;
    resize: vertical;
  }

  .answer {
    margin: 0;
    padding: 6px 8px;
    border-radius: 6px;
    background: var(--qx-bg-window);
    color: var(--qx-text-secondary);
    white-space: pre-wrap;
  }

  .actions {
    display: flex;
    align-items: center;
    gap: 6px;
    margin-top: var(--qx-space-3);
  }

  .actions button {
    height: 26px;
    padding: 0 12px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: transparent;
    color: var(--qx-text);
    font: inherit;
    font-size: 12px;
    cursor: pointer;
  }

  .actions .send {
    border-color: transparent;
    background: var(--qx-accent);
    color: #fff;
  }

  .actions .send:disabled {
    opacity: 0.5;
    cursor: default;
  }

  .actions .skip {
    margin-left: auto;
    border-color: transparent;
    color: var(--qx-text-secondary);
  }

  .decision {
    margin-top: var(--qx-space-2);
    color: var(--qx-text-secondary);
    font-size: 12px;
  }
</style>
