<script lang="ts">
  /**
   * O4 (owner, 2026-12-01): the assistant, always in sight at the top of the sidebar. An orb that breathes while it
   * waits, moves with the user's voice while it listens, turns while it thinks, and moves with its own voice while it
   * speaks; under it, what was heard or said. A click starts a talk (like "Hey Jagnar"); while it talks, a click stops.
   * PLAN-ASSISTANT 4: the orb is now made of the face's digits (owner: a jaguar is too small to read here, the face
   * shows in the bigger views): calm while idle, swelling with its voice while it talks, a little closer while it
   * listens, and throwing out bursts while a voice job or a plan run is going on.
   * PLAN-ASSISTANT 6b (owner 2026-12-20): the tile shows the full face again, on no box, bigger than its slot and
   * reaching past the card (drawn on a layer over the page so the sidebar cannot cut it off); clicks stay on the card.
   * No name beside it any more (owner): only what it hears, says or does.
   * Owner 2026-12-21: gold digits on a faint skin, no breathing; while a big face shows (in the window, its own window
   * or flying over the screen) this one is plain: only its eyes live. Otherwise it has the full movement.
   */
  import { voice } from "$lib/stores/voice.svelte";
  import { followWords } from "$lib/voiceFollow";
  import { ui } from "$lib/stores/ui.svelte";
  import { runner } from "$lib/stores/runner.svelte";
  import { faceStateFor } from "$lib/assistant/faceEngine";
  import { assistantLayer } from "$lib/assistant/layer.svelte";
  import AssistantFace from "./AssistantFace.svelte";

  let { collapsed = false }: { collapsed?: boolean } = $props();

  /** How much bigger the face is than its slot. */
  const SPILL = 2.15;

  /**
   * Moves the face onto the page (out of the sidebar, which cuts off what overflows) and keeps it over its slot: centred
   * on it, a little higher, SPILL times its size. Hidden while the slot has no size.
   */
  function spill(node: HTMLElement) {
    const slot = node.parentElement!;
    const nav = slot.closest("nav") ?? slot;
    document.body.appendChild(node);
    const place = () => {
      const r = slot.getBoundingClientRect();
      node.style.display = r.width ? "" : "none";
      const size = r.width * SPILL;
      node.style.width = node.style.height = `${size}px`;
      node.style.left = `${r.left + r.width / 2 - size / 2}px`;
      node.style.top = `${r.top + r.height / 2 - size * 0.6}px`;
    };
    const ro = new ResizeObserver(place);
    for (const el of [slot, nav, document.documentElement]) ro.observe(el);
    window.addEventListener("resize", place);
    place();
    return {
      destroy() {
        ro.disconnect();
        window.removeEventListener("resize", place);
        node.remove();
      },
    };
  }

  // Working without the screen ("look into it") glows like speaking, with what it is doing under the name.
  let mode = $derived(voice.assistantMode);
  /** The face's state: talking and listening follow the voice; a voice job or a plan run makes the orb. */
  let face = $derived(faceStateFor(mode, runner.running));
  /** Its own voice while it speaks (the jaw and the eyes follow it). */
  let level = $derived(mode === "speaking" ? Math.min(1, voice.outLevel * 1.6) : 0);
  /** The user's voice while it listens, and the moment it thinks: the head moves with them (6d). */
  let heard = $derived(mode === "listening" ? Math.min(1, voice.level * 1.6) : 0);
  let thinking = $derived(mode === "waiting");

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
            : (mode === "idle" && voice.researching && (voice.researching.note || "Researching…")) ||
              (mode === "idle" && followWords(voice.chatFollow)) ||
              (WORDS[mode] ?? mode),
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
  <span class="slot" aria-hidden="true">
    <span class="face-float" data-state={mode} use:spill>
      <AssistantFace
        state={face}
        {level}
        {heard}
        {thinking}
        small
        breathe={false}
        plain={assistantLayer.bigFaceShown}
      />
    </span>
  </span>
  {#if !collapsed}
    <span class="line">{line}</span>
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

  /* The face's place in the card; the face itself floats over it (no box), bigger than the slot. */
  .slot {
    flex: none;
    width: 44px;
    height: 44px;
  }

  .collapsed .slot {
    width: 34px;
    height: 34px;
  }

  /* On the page, over the sidebar and the title bar but under menus and dialogs; never takes a click. A soft dark
     shadow behind the head (not a box) lets it read on light themes too. */
  .face-float {
    position: fixed;
    z-index: 8;
    pointer-events: none;
    /* The same list of filters in every state (grayscale 0 here): the Mac's WebKit does not blend lists of different
       shapes and stayed grey after the voice started (off -> idle). */
    filter: grayscale(0) drop-shadow(0 0 5px rgba(0, 0, 0, 0.45));
    transition:
      opacity 0.4s,
      filter 0.4s;
  }

  /* Voice off or muted: the face stays, dimmed. */
  .face-float[data-state="off"],
  .face-float[data-state="muted"] {
    opacity: 0.45;
    filter: grayscale(0.7) drop-shadow(0 0 5px rgba(0, 0, 0, 0.45));
  }

  .line {
    min-width: 0;
    overflow: hidden;
    color: var(--qx-text-secondary);
    white-space: nowrap;
    text-overflow: ellipsis;
  }
</style>
