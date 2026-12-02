<script lang="ts">
  import PlainText from "./PlainText.svelte";
  /**
   * n1: a blocked or unfinished plan step's question, laid out so it can be answered without the chat: the headline,
   * what happened, why it needs the owner, what is needed, the exact text to copy, and what Jagnar can do itself.
   * Used by the Inbox question and the run panel, so a question reads the same everywhere.
   */
  import type { HoldCard } from "$lib/plan/holdask";
  import { copyText } from "$lib/stores/contextMenu.svelte";

  import { invoke } from "@tauri-apps/api/core";
  import { platform } from "$lib/platform.svelte";
  import { switcher } from "$lib/stores/switcher.svelte";

  let {
    card,
    projectId = "",
    inCopy = "",
    onadmin,
  }: {
    card: HoldCard;
    projectId?: string;
    inCopy?: string;
    /** The command ran as administrator: what to send the step as the answer. */
    onadmin?: (answer: string) => void;
  } = $props();

  // Owner 2026-12-03: a step that needs one command run as administrator (reloading nginx) gets a button; Windows asks
  // Yes or No in its own prompt, and the result goes to the step, which goes on by itself. This PC only.
  const canAdmin = $derived(
    !!card.admin?.trim() && !!projectId && !!onadmin && platform.os === "windows" && switcher.shown === null,
  );
  let adminBusy = $state(false);
  let adminError = $state("");
  async function runAdmin() {
    if (!card.admin || adminBusy) return;
    adminBusy = true;
    adminError = "";
    try {
      const r = await invoke<{ code: number; output: string }>("run_as_admin", {
        projectId,
        command: card.admin,
        inCopy: inCopy || null,
      });
      const out = r.output.trim();
      onadmin?.(
        `I ran it as administrator: "${card.admin}" (exit code ${r.code}).${out ? ` It printed: ${out.slice(-1500)}` : ""} Go on from there.`,
      );
    } catch (e) {
      adminError = e instanceof Error ? e.message : String(e);
    } finally {
      adminBusy = false;
    }
  }

  let copied = $state(false);
  let timer: ReturnType<typeof setTimeout> | null = null;

  async function copy() {
    if (!card.snippet) return;
    copied = await copyText(card.snippet.text);
    if (timer) clearTimeout(timer);
    timer = setTimeout(() => (copied = false), 2000);
  }

  const parts = $derived(
    [
      ["What happened", card.happened],
      ["Why it needs you", card.whyYou],
      ["What is needed", card.wanted],
    ].filter((p): p is [string, string] => !!p[1]?.trim()),
  );
</script>

<div class="card">
  {#if card.reply?.trim()}<p class="reply"><PlainText text={card.reply} /></p>{/if}
  <!-- The owner's rule (2026-12-02): a short question and a one-line suggestion; the rest only when asked for. -->
  <p class="headline"><PlainText text={card.headline} /></p>
  {#if card.canDo?.trim()}<p class="can-do"><PlainText text={card.canDo} /></p>{/if}
  {#if canAdmin}
    <div class="admin">
      <button
        type="button"
        class="primary"
        disabled={adminBusy}
        title="Windows asks you Yes or No first; only your Yes runs it"
        onclick={() => void runAdmin()}
        >{adminBusy ? "Waiting for your Yes in Windows…" : "Run as administrator"}</button
      >
      <code>{card.admin}</code>
    </div>
    {#if adminError}<p class="admin-error">{adminError}</p>{/if}
  {/if}
  {#if parts.length || card.snippet?.text}
    <details class="more">
      <summary>Details</summary>
      {#each parts as [label, text] (label)}
        <p class="part"><span class="label">{label}:</span> <PlainText {text} /></p>
      {/each}
      {#if card.snippet?.text}
        <div class="snippet">
          <div class="snippet-head">
            <span class="label">{card.snippet.label || "Copy this"}</span>
            <button type="button" class="copy" onclick={() => void copy()}>{copied ? "Copied" : "Copy"}</button>
          </div>
          <pre>{card.snippet.text}</pre>
        </div>
      {/if}
    </details>
  {/if}
</div>

<style>
  .admin {
    display: flex;
    align-items: center;
    gap: var(--qx-space-2);
    margin: 0 0 6px;
    flex-wrap: wrap;
  }
  .admin code {
    font-family: var(--qx-font-mono);
    color: var(--qx-text-secondary);
  }
  .admin-error {
    color: var(--qx-status-failed);
  }
  .admin {
    display: flex;
    align-items: center;
    gap: var(--qx-space-2);
    margin: 0 0 6px;
    flex-wrap: wrap;
  }
  .admin code {
    font-family: var(--qx-font-mono);
    color: var(--qx-text-secondary);
  }
  .admin-error {
    color: var(--qx-status-failed);
  }
  .card {
    margin: 0 0 8px;
  }

  p {
    margin: 0 0 6px;
    white-space: pre-wrap;
  }

  .headline {
    font-weight: 600;
  }

  .reply {
    padding: 6px 8px;
    border-left: 2px solid var(--qx-accent);
    background: color-mix(in srgb, var(--qx-accent) 8%, transparent);
  }

  .part {
    color: var(--qx-text-secondary);
  }

  .more summary {
    margin: 0 0 6px;
    color: var(--qx-text-secondary);
    font-size: 0.92em;
    cursor: pointer;
  }

  .label {
    color: var(--qx-text);
    font-weight: 500;
  }

  .snippet {
    margin: 0 0 6px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    overflow: hidden;
  }

  .snippet-head {
    display: flex;
    align-items: center;
    justify-content: space-between;
    gap: 8px;
    padding: 3px 8px;
    border-bottom: 1px solid var(--qx-border);
    font-size: 0.92em;
  }

  pre {
    margin: 0;
    padding: 6px 8px;
    overflow-x: auto;
    background: var(--qx-bg-window);
    font-family: var(--qx-font-mono);
    font-size: 0.92em;
    white-space: pre;
  }

  .copy {
    padding: 1px 8px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: transparent;
    color: inherit;
    font: inherit;
    cursor: pointer;
  }
</style>
