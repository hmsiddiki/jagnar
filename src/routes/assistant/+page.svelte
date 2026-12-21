<script lang="ts">
  /**
   * The assistant's own window (PLAN-ASSISTANT 6): the assistant's stage (face in the centre, widgets on the left:
   * the plan run, reminders, tasks; the conversation rolling like film credits on the right). It can be moved to the
   * next monitor and made full screen; the system's own window buttons work too. It follows the voice itself; the
   * conversation and the plan run come from the main window.
   */
  import { onMount } from "svelte";
  import Maximize from "@lucide/svelte/icons/maximize";
  import Minimize from "@lucide/svelte/icons/minimize";
  import MonitorUp from "@lucide/svelte/icons/monitor-up";
  import { getCurrentWindow, availableMonitors, PhysicalPosition } from "@tauri-apps/api/window";
  import { voice, type TalkLine } from "$lib/stores/voice.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { faceStateFor } from "$lib/assistant/faceEngine";
  import { followMainWindow, nextMonitorPlace, type RunGlance } from "$lib/assistant/window.svelte";
  import AssistantStage from "$lib/components/AssistantStage.svelte";

  let lines = $state<TalkLine[]>([]);
  let talker = $state("");
  let run = $state<RunGlance | null>(null);
  let full = $state(false);
  let monitors = $state(1);

  let mode = $derived(voice.assistantMode);
  let face = $derived(faceStateFor(mode, !!run?.running));
  let level = $derived(mode === "speaking" ? Math.min(1, voice.outLevel * 1.6) : 0);
  /** The user's voice while it listens, and the moment it thinks: the head moves with them (6d). */
  let heard = $derived(mode === "listening" ? Math.min(1, voice.level * 1.6) : 0);
  let thinking = $derived(mode === "waiting");

  const WORDS: Record<string, string> = {
    off: "Voice is off",
    muted: "Muted",
    idle: 'Say "Hey Jagnar"',
    listening: "Listening…",
    waiting: "Thinking…",
    speaking: "Speaking…",
    working: "Looking into it…",
  };
  let status = $derived(
    run?.running && mode !== "speaking" && mode !== "listening" ? "A plan is running" : (WORDS[mode] ?? mode),
  );

  async function toggleFull(): Promise<void> {
    const w = getCurrentWindow();
    full = !(await w.isFullscreen());
    await w.setFullscreen(full);
  }

  /** Moves the window to the next monitor; full screen stays full screen there. */
  async function nextScreen(): Promise<void> {
    const w = getCurrentWindow();
    const wasFull = await w.isFullscreen();
    if (wasFull) await w.setFullscreen(false);
    const [pos, size, list] = await Promise.all([w.outerPosition(), w.outerSize(), availableMonitors()]);
    const to = nextMonitorPlace(
      list.map((m) => ({ x: m.position.x, y: m.position.y, w: m.size.width, h: m.size.height })),
      { x: pos.x, y: pos.y, w: size.width, h: size.height },
    );
    if (to) await w.setPosition(new PhysicalPosition(to.x, to.y));
    if (wasFull) await w.setFullscreen(true);
  }

  function onKey(e: KeyboardEvent): void {
    if (e.key === "Escape" && full) void toggleFull();
  }

  onMount(() => {
    void voice.follow();
    void tasks.show();
    void availableMonitors().then((m) => (monitors = m.length));
    void getCurrentWindow()
      .isFullscreen()
      .then((f) => (full = f));
    let stop: (() => void) | null = null;
    void followMainWindow((s) => {
      lines = s.lines;
      run = s.run;
      talker = s.talker ?? "";
    }).then((f) => (stop = f));
    return () => stop?.();
  });
</script>

<svelte:window onkeydown={onKey} />

<div class="room">
  <div class="tools">
    {#if monitors > 1}
      <button type="button" title="Move to the next screen" onclick={() => void nextScreen()}>
        <MonitorUp size={16} />
      </button>
    {/if}
    <button type="button" title={full ? "Leave full screen (Esc)" : "Full screen"} onclick={() => void toggleFull()}>
      {#if full}<Minimize size={16} />{:else}<Maximize size={16} />{/if}
    </button>
  </div>

  <AssistantStage
    {face}
    {level}
    {heard}
    {thinking}
    dim={mode === "off" || mode === "muted"}
    {status}
    {lines}
    {run}
    {talker}
  >
    {#snippet empty()}<span>Say "Hey Jagnar". What you both say rolls here.</span>{/snippet}
  </AssistantStage>
</div>

<style>
  :global(html),
  :global(body) {
    margin: 0;
    height: 100%;
    overflow: hidden;
    background: #030608;
  }

  .room {
    height: 100vh;
  }

  .tools {
    position: fixed;
    top: 10px;
    right: 12px;
    display: flex;
    gap: 6px;
    z-index: 2;
  }

  .tools button {
    display: grid;
    place-items: center;
    width: 30px;
    height: 30px;
    border: 1px solid rgba(240, 170, 70, 0.3);
    border-radius: 8px;
    background: rgba(20, 30, 38, 0.7);
    color: #e9c58a;
    cursor: pointer;
  }

  .tools button:hover {
    border-color: rgba(240, 170, 70, 0.8);
  }
</style>
