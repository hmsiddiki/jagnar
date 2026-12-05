<script lang="ts">
  /**
   * O4 (owner, 2026-12-01): the assistant, always in sight at the top of the sidebar. An orb that breathes while it
   * waits, moves with the user's voice while it listens, turns while it thinks, and moves with its own voice while it
   * speaks; under it, what was heard or said. A click starts a talk (like "Hey Jagnar"); while it talks, a click stops.
   */
  import { voice } from "$lib/stores/voice.svelte";
  import { ui } from "$lib/stores/ui.svelte";

  let { collapsed = false }: { collapsed?: boolean } = $props();

  // Working without the screen ("look into it") glows like speaking, with what it is doing under the name.
  let mode = $derived(
    !voice.on
      ? "off"
      : voice.state === "muted"
        ? "muted"
        : voice.working && voice.state !== "speaking" && voice.state !== "listening"
          ? "working"
          : voice.state,
  );
  /** How strongly the orb moves now: the user's voice while listening, its own while speaking. */
  let level = $derived(mode === "listening" ? voice.level : mode === "speaking" ? voice.outLevel : 0);
  // Five bars, each a little different, so it looks like a voice and not a meter.
  const SHAPE = [0.55, 0.85, 1, 0.8, 0.6];
  let tick = $state(0);
  $effect(() => {
    if (mode !== "listening" && mode !== "speaking") return;
    const id = setInterval(() => (tick = (tick + 1) % 1000), 90);
    return () => clearInterval(id);
  });
  function bar(i: number): number {
    const wobble = 0.75 + 0.25 * Math.sin(tick * 0.9 + i * 1.7);
    return Math.max(0.12, Math.min(1, level * 1.6 * SHAPE[i] * wobble));
  }

  const WORDS: Record<string, string> = {
    off: "Voice is off: click to set it up",
    muted: "Muted",
    setup: "Getting the voice ready…",
    starting: "Starting…",
    idle: 'Say "Hey Jagnar" or click',
    listening: "Listening…",
    waiting: "Thinking…",
    speaking: "Speaking…",
    working: "Looking into it…",
  };
  /** Keep listening (a long conversation): it listens until the user says stop. */
  let stay = $derived(!!voice.status?.settings.stay && mode !== "off" && mode !== "muted");
  let line = $derived(
    mode === "speaking" && voice.said
      ? voice.said
      : mode === "working"
        ? voice.working
        : (mode === "waiting" || mode === "listening") && voice.heard
          ? `“${voice.heard}”`
          : stay && (mode === "listening" || mode === "idle")
            ? "Keeping listening: say stop to end"
            : (WORDS[mode] ?? mode),
  );

  function click() {
    if (mode === "off" || mode === "setup" || mode === "starting") return ui.openSettings("voice");
    if (mode === "muted") return void voice.mute(false);
    // Keep listening: a click ends it (as saying stop does).
    if (stay) return void voice.set({ stay: false }).then(() => voice.stop().catch(() => {}));
    if (mode === "idle") return void voice.listen("wake").catch(() => {});
    void voice.stop().catch(() => {});
  }
</script>

<button
  type="button"
  class="assistant"
  class:collapsed
  data-state={mode}
  class:stay
  title={stay
    ? "Keeping listening: click to stop"
    : mode === "idle"
      ? "Talk to Jagnar"
      : mode === "off"
        ? "Set up the voice"
        : "Click to stop"}
  aria-label="Jagnar assistant: {WORDS[mode] ?? mode}"
  onclick={click}
>
  <span class="orb" aria-hidden="true">
    <span class="glow"></span>
    <span class="core">
      {#if mode === "listening" || mode === "speaking"}
        {#each SHAPE as _, i (i)}<span class="bar" style:height="{bar(i) * 100}%"></span>{/each}
      {:else if mode === "waiting" || mode === "working"}
        <span class="ring"></span>
      {:else}
        <span class="dot"></span>
      {/if}
    </span>
  </span>
  {#if !collapsed}
    <span class="text">
      <strong>Jagnar</strong>
      <span class="line">{line}</span>
    </span>
  {/if}
</button>

<style>
  .assistant {
    display: flex;
    gap: 10px;
    align-items: center;
    width: calc(100% - 12px);
    margin: 6px 6px 2px;
    padding: 8px 10px;
    border: 1px solid var(--qx-border);
    border-radius: 12px;
    background: var(--qx-bg-raised);
    color: var(--qx-text);
    text-align: left;
    cursor: pointer;
    font-size: 12px;
  }

  .assistant:hover {
    border-color: color-mix(in srgb, var(--qx-accent, #3b82f6) 60%, var(--qx-border));
  }

  /* Keep listening: a steady red edge, so it is plain that everything near the computer is heard. */
  .assistant.stay {
    border-color: color-mix(in srgb, #ef4444 70%, var(--qx-border));
  }

  .assistant.collapsed {
    justify-content: center;
    padding: 6px;
  }

  .orb {
    position: relative;
    display: grid;
    flex: none;
    place-items: center;
    width: 34px;
    height: 34px;
    --c1: #3b82f6;
    --c2: #8b5cf6;
  }

  [data-state="listening"] .orb {
    --c1: #ef4444;
    --c2: #f97316;
  }

  [data-state="speaking"] .orb,
  [data-state="working"] .orb {
    --c1: #10b981;
    --c2: #3b82f6;
  }

  [data-state="off"] .orb,
  [data-state="muted"] .orb {
    --c1: #52525b;
    --c2: #3f3f46;
  }

  .glow {
    position: absolute;
    inset: -3px;
    border-radius: 50%;
    background: radial-gradient(circle, color-mix(in srgb, var(--c1) 55%, transparent), transparent 70%);
    animation: breathe 3.2s ease-in-out infinite;
  }

  [data-state="listening"] .glow,
  [data-state="speaking"] .glow,
  [data-state="working"] .glow {
    animation-duration: 1.1s;
  }

  [data-state="off"] .glow,
  [data-state="muted"] .glow {
    animation: none;
    opacity: 0.3;
  }

  .core {
    position: relative;
    display: flex;
    gap: 2px;
    align-items: center;
    justify-content: center;
    width: 30px;
    height: 30px;
    border-radius: 50%;
    background: linear-gradient(135deg, var(--c1), var(--c2));
    box-shadow: 0 0 10px color-mix(in srgb, var(--c1) 50%, transparent);
  }

  .bar {
    width: 3px;
    border-radius: 2px;
    background: rgba(255, 255, 255, 0.92);
    max-height: 18px;
    transition: height 0.09s linear;
  }

  .dot {
    width: 8px;
    height: 8px;
    border-radius: 50%;
    background: rgba(255, 255, 255, 0.9);
    animation: breathe 3.2s ease-in-out infinite;
  }

  .ring {
    width: 16px;
    height: 16px;
    border: 2px solid rgba(255, 255, 255, 0.35);
    border-top-color: white;
    border-radius: 50%;
    animation: spin 0.8s linear infinite;
  }

  .text {
    display: grid;
    min-width: 0;
  }

  .line {
    overflow: hidden;
    color: var(--qx-text-secondary);
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  @keyframes breathe {
    0%,
    100% {
      transform: scale(0.92);
      opacity: 0.75;
    }
    50% {
      transform: scale(1.08);
      opacity: 1;
    }
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .glow,
    .dot,
    .ring {
      animation: none;
    }
  }
</style>
