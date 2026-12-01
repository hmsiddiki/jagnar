<script lang="ts">
  /**
   * O4: the voice's small always-on-top bubble (Settings, Voice: "A small bubble on top of everything"). Shown by the
   * main window while the voice listens, thinks or talks; it follows the voice itself. A click stops the talk.
   */
  import Mic from "@lucide/svelte/icons/mic";
  import AudioLines from "@lucide/svelte/icons/audio-lines";
  import LoaderCircle from "@lucide/svelte/icons/loader-circle";
  import { onMount } from "svelte";
  import { voice } from "$lib/stores/voice.svelte";

  onMount(() => {
    void voice.follow();
  });

  const WORDS: Record<string, string> = {
    listening: "Listening…",
    waiting: "Thinking…",
    speaking: "Talking…",
    idle: "Jagnar",
  };
</script>

<button
  type="button"
  class="bubble"
  class:hearing={voice.state === "listening"}
  style:--level={voice.level}
  title="Click to stop"
  onclick={() => void voice.stop().catch(() => {})}
>
  <span class="dot">
    {#if voice.state === "speaking"}<AudioLines size={18} />{:else if voice.state === "waiting"}<LoaderCircle
        size={18}
        class="spin"
      />{:else}<Mic size={18} />{/if}
  </span>
  <span class="text">
    <strong>{WORDS[voice.state] ?? "Jagnar"}</strong>
    {#if voice.heard && voice.state !== "listening"}<span class="heard">{voice.heard}</span>{/if}
  </span>
</button>

<style>
  :global(html),
  :global(body) {
    margin: 0;
    height: 100%;
    overflow: hidden;
    background: #18181b;
  }

  .bubble {
    display: flex;
    gap: 12px;
    align-items: center;
    width: 100%;
    height: 100vh;
    padding: 0 14px;
    border: 1px solid #3f3f46;
    border-radius: 12px;
    background: #18181b;
    color: #e4e4e7;
    font:
      13px system-ui,
      sans-serif;
    text-align: left;
    cursor: pointer;
    box-sizing: border-box;
  }

  .dot {
    display: grid;
    flex: none;
    place-items: center;
    width: 38px;
    height: 38px;
    border-radius: 50%;
    background: #2563eb;
    color: white;
  }

  .hearing .dot {
    background: #dc2626;
    box-shadow: 0 0 0 calc(2px + var(--level) * 8px) rgba(220, 38, 38, 0.35);
    transition: box-shadow 0.1s;
  }

  .text {
    display: grid;
    min-width: 0;
  }

  .heard {
    overflow: hidden;
    color: #a1a1aa;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  :global(.spin) {
    animation: spin 1s linear infinite;
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }
</style>
