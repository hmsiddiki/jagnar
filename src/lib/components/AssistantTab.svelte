<script lang="ts">
  /**
   * The assistant tab in the bottom panel, beside the terminals (PLAN-ASSISTANT 5): Jagnar's full face on the left
   * (it becomes the orb while a voice job or a plan run is going on), the conversation so far on the right. It never
   * replaces a terminal; it opens from the panel bar and closes with its own X.
   */
  import { tick } from "svelte";
  import { voice } from "$lib/stores/voice.svelte";
  import { runner } from "$lib/stores/runner.svelte";
  import { ui } from "$lib/stores/ui.svelte";
  import { faceStateFor } from "$lib/assistant/faceEngine";
  import AssistantFace from "./AssistantFace.svelte";
  import ExternalLink from "@lucide/svelte/icons/external-link";
  import { openAssistantWindow } from "$lib/assistant/window.svelte";

  let popError = $state("");
  function popOut(): void {
    popError = "";
    openAssistantWindow().catch(
      (e) => (popError = `Could not open the window: ${e instanceof Error ? e.message : String(e)}`),
    );
  }

  let mode = $derived(voice.assistantMode);
  let face = $derived(faceStateFor(mode, runner.running));
  let level = $derived(mode === "speaking" ? Math.min(1, voice.outLevel * 1.6) : 0);

  const WORDS: Record<string, string> = {
    off: "Voice is off",
    muted: "Muted",
    setup: "Getting the voice ready…",
    starting: "Starting…",
    idle: 'Say "Hey Jagnar"',
    listening: "Listening…",
    waiting: "Thinking…",
    speaking: "Speaking…",
    working: "Looking into it…",
  };
  let status = $derived(
    runner.running && mode !== "speaking" && mode !== "listening" ? "A plan is running" : (WORDS[mode] ?? mode),
  );

  // The newest line stays in sight, unless the user scrolled up to read.
  let list: HTMLDivElement | undefined = $state();
  let atBottom = true;
  $effect(() => {
    void voice.lines.length;
    if (!atBottom || !list) return;
    void tick().then(() => list && (list.scrollTop = list.scrollHeight));
  });
  function onScroll(): void {
    if (list) atBottom = list.scrollHeight - list.scrollTop - list.clientHeight < 24;
  }

  const time = (at: number) => new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
</script>

<div class="assistant-tab">
  <div class="face-side" class:dim={mode === "off" || mode === "muted"}>
    <div class="face"><AssistantFace state={face} {level} /></div>
    <span class="status">{status}</span>
  </div>
  <button type="button" class="pop" title="Open in its own window (full screen, any monitor)" onclick={popOut}>
    <ExternalLink size={13} /> Own window
  </button>
  {#if popError}<span class="pop-error">{popError}</span>{/if}
  <div class="talk" bind:this={list} onscroll={onScroll} role="log" aria-label="Conversation with Jagnar">
    {#if voice.lines.length === 0}
      <div class="empty">
        {#if mode === "off"}
          <span>The voice is off.</span>
          <button type="button" onclick={() => ui.openSettings("voice")}>Set up the voice</button>
        {:else}
          <span>Say "Hey Jagnar" or click Jagnar at the top of the sidebar to talk. What you both say shows here.</span>
        {/if}
      </div>
    {:else}
      {#each voice.lines as l (l.at + l.who + l.text)}
        <div class="line" class:you={l.who === "you"}>
          <span class="who">{l.who === "you" ? "You" : "Jagnar"} <time>{time(l.at)}</time></span>
          <span class="text">{l.text}</span>
        </div>
      {/each}
    {/if}
  </div>
</div>

<style>
  .assistant-tab {
    position: relative;
    display: flex;
    gap: 12px;
    height: 100%;
    min-height: 0;
    padding: 8px 12px;
    box-sizing: border-box;
  }

  .face-side {
    display: flex;
    flex: none;
    flex-direction: column;
    align-items: center;
    gap: 4px;
    height: 100%;
    transition:
      opacity 0.4s,
      filter 0.4s;
  }

  .face-side.dim {
    opacity: 0.45;
    filter: grayscale(0.7);
  }

  /* The face stays square at the panel's height, on its own dark tile in both themes. */
  .face {
    flex: 1;
    min-height: 0;
    aspect-ratio: 1;
    max-width: 360px;
    overflow: hidden;
    border-radius: 12px;
    background: radial-gradient(circle at 50% 45%, #0d1a22, #030608 75%);
  }

  .pop {
    position: absolute;
    top: 6px;
    right: 10px;
    display: flex;
    gap: 4px;
    align-items: center;
    padding: 3px 8px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: var(--qx-bg-raised);
    color: var(--qx-text-secondary);
    font-size: 11px;
    cursor: pointer;
  }

  .pop:hover {
    color: var(--qx-text);
  }

  .pop-error {
    position: absolute;
    top: 34px;
    right: 10px;
    color: #f87171;
    font-size: 11px;
  }

  .status {
    color: var(--qx-text-secondary);
    font-size: 11px;
    white-space: nowrap;
  }

  .talk {
    display: flex;
    flex: 1;
    flex-direction: column;
    gap: 8px;
    min-width: 0;
    overflow-y: auto;
    font-size: 12.5px;
  }

  .empty {
    display: flex;
    flex-direction: column;
    gap: 8px;
    align-items: flex-start;
    margin: auto 0;
    color: var(--qx-text-secondary);
  }

  .empty button {
    padding: 4px 10px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: var(--qx-bg-raised);
    color: var(--qx-text);
    cursor: pointer;
  }

  .line {
    display: grid;
    gap: 2px;
    max-width: 80ch;
  }

  .who {
    color: color-mix(in srgb, #f0a840 80%, var(--qx-text));
    font-size: 11px;
    font-weight: 600;
  }

  .line.you .who {
    color: var(--qx-text-secondary);
  }

  .who time {
    margin-left: 4px;
    font-weight: 400;
    opacity: 0.7;
  }

  .text {
    color: var(--qx-text);
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }
</style>
