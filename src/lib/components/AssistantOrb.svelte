<script lang="ts">
  /**
   * O4 (owner, 2026-12-01): the assistant, always in sight at the top of the sidebar. An orb that breathes while it
   * waits, moves with the user's voice while it listens, turns while it thinks, and moves with its own voice while it
   * speaks; under it, what was heard or said. A click starts a talk (like "Hey Jagnar"); while it talks, a click stops.
   * PLAN-ASSISTANT 4: the orb is now made of the face's digits (owner: a jaguar is too small to read here, the face
   * shows in the bigger views): calm while idle, swelling with its voice while it talks, a little closer while it
   * listens, and throwing out bursts while a voice job or a plan run is going on.
   */
  import { voice } from "$lib/stores/voice.svelte";
  import { ui } from "$lib/stores/ui.svelte";
  import { runner } from "$lib/stores/runner.svelte";
  import { faceStateFor } from "$lib/assistant/faceEngine";
  import AssistantFace from "./AssistantFace.svelte";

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
  /** The face's state: talking and listening follow the voice; a voice job or a plan run makes the orb. */
  let face = $derived(faceStateFor(mode, runner.running));
  /** Its own voice while it speaks (the jaw and the eyes follow it). */
  let level = $derived(mode === "speaking" ? Math.min(1, voice.outLevel * 1.6) : 0);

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
    <AssistantFace state={face} {level} orbOnly />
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

  /* The orb sits on its own dark tile in both themes, as it was drawn. */
  .orb {
    position: relative;
    flex: none;
    width: 40px;
    height: 40px;
    overflow: hidden;
    border-radius: 10px;
    background: radial-gradient(circle at 50% 45%, #0d1a22, #030608 75%);
    transition:
      opacity 0.4s,
      filter 0.4s;
  }

  /* Voice off or muted: the orb stays, dimmed. */
  [data-state="off"] .orb,
  [data-state="muted"] .orb {
    opacity: 0.45;
    filter: grayscale(0.7);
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
</style>
