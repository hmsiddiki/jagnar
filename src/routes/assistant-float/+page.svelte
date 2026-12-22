<script lang="ts">
  /**
   * PLAN-ASSISTANT 7: Jagnar's face floating on top of everything, in a small transparent window with no frame. Only
   * the face takes clicks: elsewhere the mouse goes through to whatever is under it (the float asks where the mouse
   * is a few times a second and lets it through when it is off the face). Drag the face to move it (the place is
   * remembered); a click talks, as the sidebar's face does; while the mouse is on it two small buttons show: back
   * into the window, and hide. It follows the voice itself; a plan run comes from the main window, and it closes with
   * the main window.
   */
  import { onMount } from "svelte";
  import { emitTo } from "@tauri-apps/api/event";
  import { invoke } from "@tauri-apps/api/core";
  import { getCurrentWindow, cursorPosition } from "@tauri-apps/api/window";
  import PanelRight from "@lucide/svelte/icons/panel-right";
  import EyeOff from "@lucide/svelte/icons/eye-off";
  import { voice } from "$lib/stores/voice.svelte";
  import { faceStateFor } from "$lib/assistant/faceEngine";
  import { followMainWindow } from "$lib/assistant/window.svelte";
  import { FLOAT_POS_KEY, onFace, windowFraction } from "$lib/assistant/float";
  import { fade } from "svelte/transition";
  import AssistantFace from "$lib/components/AssistantFace.svelte";
  import AssistantRings from "$lib/components/AssistantRings.svelte";

  let running = $state(false);
  /** The mouse is on the face (or its buttons): they show, and the window takes clicks. */
  let over = $state(false);

  let mode = $derived(voice.assistantMode);
  let face = $derived(faceStateFor(mode, running));
  let level = $derived(mode === "speaking" ? Math.min(1, voice.outLevel * 1.6) : 0);
  let heard = $derived(mode === "listening" ? Math.min(1, voice.level * 1.6) : 0);
  let thinking = $derived(mode === "waiting");
  let dim = $derived(mode === "off" || mode === "muted");
  /** Owner 2026-12-22: while it listens, thinks, talks or works (or a plan runs) the HUD circle shows round the head,
   * touching it and the window's edge, as on the website; resting, the head floats plain. */
  let active = $derived(running || ["listening", "waiting", "speaking", "working"].includes(mode));
  let busy = $derived(face === "talk" || face === "listen" || face === "task");

  const win = getCurrentWindow();

  /** A click talks (as "Hey Jagnar"), and stops a talk going on. */
  function talk(): void {
    if (mode === "idle") return void voice.listen("wake").catch(() => {});
    if (mode === "listening" || mode === "waiting" || mode === "speaking" || mode === "working")
      void voice.stop().catch(() => {});
  }

  /** Back into the window: closing this window brings the layer back there. */
  function back(): void {
    void invoke("assistant_float", { show: false }).catch(() => {});
  }

  /** Hidden everywhere: the main window hides its layer too, then this window closes. */
  function hide(): void {
    void emitTo("main", "assistant-view-ask", "hide").finally(back);
  }

  // A press on the face: a small move starts dragging the window, a press without a move is a click.
  let down: { x: number; y: number } | null = null;
  function press(e: PointerEvent): void {
    if (e.button !== 0 || (e.target as HTMLElement).closest("button")) return;
    down = { x: e.screenX, y: e.screenY };
  }
  function move(e: PointerEvent): void {
    if (!down || Math.hypot(e.screenX - down.x, e.screenY - down.y) < 4) return;
    down = null;
    void win.startDragging().catch(() => {});
  }
  function release(): void {
    if (down) talk();
    down = null;
  }

  onMount(() => {
    void voice.follow();
    let stopFollow: (() => void) | null = null;
    void followMainWindow((s) => (running = !!s.run?.running)).then((f) => (stopFollow = f));

    // where the window is and how big (asked again when it moves), to tell whether the mouse is on the face
    let pos = { x: 0, y: 0 },
      size = { width: 1, height: 1 },
      ignoring: boolean | null = null,
      saveTimer: ReturnType<typeof setTimeout> | undefined;
    const measure = async () => {
      const [p, s] = await Promise.all([win.outerPosition(), win.outerSize()]);
      pos = { x: p.x, y: p.y };
      size = { width: s.width, height: s.height };
    };
    void measure().catch(() => {});
    let unMoved: (() => void) | null = null;
    void win
      .onMoved(({ payload }) => {
        pos = { x: payload.x, y: payload.y };
        clearTimeout(saveTimer);
        saveTimer = setTimeout(async () => {
          const k = await win.scaleFactor().catch(() => 1);
          localStorage.setItem(FLOAT_POS_KEY, JSON.stringify({ x: pos.x / k, y: pos.y / k }));
        }, 400);
      })
      .then((u) => (unMoved = u));

    const poll = setInterval(async () => {
      try {
        const m = await cursorPosition();
        const { fx, fy } = windowFraction(m, pos, size);
        const hit = onFace(fx, fy, over);
        over = hit;
        if (ignoring !== !hit) {
          ignoring = !hit;
          await win.setIgnoreCursorEvents(!hit);
        }
      } catch {
        // no cursor position on this system: the whole window takes clicks
        if (ignoring !== false) {
          ignoring = false;
          await win.setIgnoreCursorEvents(false).catch(() => {});
        }
      }
    }, 100);

    return () => {
      clearInterval(poll);
      clearTimeout(saveTimer);
      unMoved?.();
      stopFollow?.();
    };
  });
</script>

<div
  class="float"
  class:dim
  role="button"
  tabindex="-1"
  aria-label="Jagnar: click to talk, drag to move"
  onpointerdown={press}
  onpointermove={move}
  onpointerup={release}
>
  <!-- small: the same fewer, bigger digits as the sidebar's face, so the two look alike and read clearly (owner 2026-12-21) -->
  {#if active}
    <div class="ring" transition:fade={{ duration: 250 }}><AssistantRings {busy} strong /></div>
  {/if}
  <AssistantFace state={face} {level} {heard} {thinking} small />
  {#if over}
    <div class="buttons">
      <button type="button" title="Back into the window" aria-label="Back into the window" onclick={back}>
        <PanelRight size={13} />
      </button>
      <button type="button" title="Hide" aria-label="Hide" onclick={hide}>
        <EyeOff size={13} />
      </button>
    </div>
  {/if}
</div>

<style>
  :global(html),
  :global(body) {
    margin: 0;
    height: 100%;
    overflow: hidden;
    background: transparent !important;
  }

  .float {
    position: fixed;
    inset: 0;
    cursor: grab;
    user-select: none;
    -webkit-user-select: none;
    outline: none;
    transition: opacity 0.4s;
  }

  /* The circle is square on the window's shorter side, centred, under the face. */
  .ring {
    position: absolute;
    inset: 0;
    container-type: size;
    pointer-events: none;
  }

  .float :global(canvas) {
    position: relative;
  }

  .float.dim {
    opacity: 0.5;
  }

  .buttons {
    position: absolute;
    bottom: 4px;
    left: 50%;
    display: flex;
    gap: 6px;
    transform: translateX(-50%);
  }

  .buttons button {
    display: grid;
    place-items: center;
    width: 26px;
    height: 22px;
    padding: 0;
    border: 1px solid rgba(255, 190, 90, 0.45);
    border-radius: 6px;
    background: rgba(6, 10, 14, 0.85);
    color: #f5c46b;
    cursor: pointer;
  }

  .buttons button:hover {
    background: rgba(40, 28, 10, 0.95);
  }
</style>
