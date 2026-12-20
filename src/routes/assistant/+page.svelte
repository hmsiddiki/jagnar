<script lang="ts">
  /**
   * The assistant's own window (PLAN-ASSISTANT 6): Jagnar's face big in the middle, widgets beside it (the plan run,
   * reminders, tasks), the latest of the conversation under it. It can be moved to the next monitor and made full
   * screen; the system's own window buttons work too. It follows the voice itself; the conversation and the plan run
   * come from the main window.
   */
  import { onMount } from "svelte";
  import Maximize from "@lucide/svelte/icons/maximize";
  import Minimize from "@lucide/svelte/icons/minimize";
  import MonitorUp from "@lucide/svelte/icons/monitor-up";
  import { getCurrentWindow, availableMonitors, PhysicalPosition } from "@tauri-apps/api/window";
  import { voice, type TalkLine } from "$lib/stores/voice.svelte";
  import { tasks, clockText, whenText } from "$lib/stores/tasks.svelte";
  import { faceStateFor } from "$lib/assistant/faceEngine";
  import { followMainWindow, nextMonitorPlace, type RunGlance } from "$lib/assistant/window.svelte";
  import AssistantFace from "$lib/components/AssistantFace.svelte";

  let lines = $state<TalkLine[]>([]);
  let run = $state<RunGlance | null>(null);
  let full = $state(false);
  let monitors = $state(1);

  let mode = $derived(voice.assistantMode);
  let face = $derived(faceStateFor(mode, !!run?.running));
  let level = $derived(mode === "speaking" ? Math.min(1, voice.outLevel * 1.6) : 0);
  let recent = $derived(lines.slice(-6));
  let reminders = $derived(
    tasks.reminders
      .filter((t) => t.state === "on" && t.nextAt)
      .sort((a, b) => (a.nextAt ?? 0) - (b.nextAt ?? 0))
      .slice(0, 5),
  );
  let jobs = $derived(tasks.tasks.filter((t) => t.state !== "done").slice(0, 6));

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
    }).then((f) => (stop = f));
    return () => stop?.();
  });

  const time = (at: number) => new Date(at).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" });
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

  <main class="centre">
    <div class="face" class:dim={mode === "off" || mode === "muted"}>
      <AssistantFace state={face} {level} />
    </div>
    <div class="status">{status}</div>
    <div class="talk" aria-live="polite">
      {#each recent as l (l.at + l.who + l.text)}
        <p class:you={l.who === "you"}><b>{l.who === "you" ? "You" : "Jagnar"}</b> {l.text}</p>
      {/each}
    </div>
  </main>

  <aside class="widgets">
    <section>
      <h2>Plan run <span class="when">{run ? run.file : ""}</span></h2>
      {#if run}
        <div class="bar"><span style:width="{run.total ? (run.done / run.total) * 100 : 0}%"></span></div>
        <p class="big">{run.done} of {run.total} steps · {run.running ? "running" : run.status}</p>
        {#if run.current}<p>Now: {run.current}</p>{/if}
        {#if run.message && !run.running}<p class="dim-text">{run.message}</p>{/if}
      {:else}
        <p class="dim-text">No plan run in this session.</p>
      {/if}
    </section>
    <section>
      <h2>Reminders</h2>
      {#each reminders as r (r.id)}
        <p><span class="when">{clockText(r.nextAt ?? 0)}</span> {r.title}</p>
      {:else}
        <p class="dim-text">No reminders coming.</p>
      {/each}
    </section>
    <section>
      <h2>Tasks</h2>
      {#each jobs as t (t.id)}
        <p>
          <span class="dot" class:ok={t.lastOk === true} class:bad={t.lastOk === false} class:going={t.running}></span>
          {t.title} <span class="when">{t.running ? "running" : whenText(t.schedule)}</span>
        </p>
      {:else}
        <p class="dim-text">No tasks.</p>
      {/each}
    </section>
  </aside>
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
    display: grid;
    grid-template-columns: 1fr minmax(220px, 300px);
    gap: 24px;
    height: 100vh;
    padding: 24px;
    box-sizing: border-box;
    background: radial-gradient(ellipse at 40% 45%, #0b1820, #030608 70%);
    color: #d8e6ee;
    font:
      13px/1.45 system-ui,
      sans-serif;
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

  .centre {
    display: flex;
    flex-direction: column;
    align-items: center;
    min-height: 0;
  }

  .face {
    flex: 1;
    width: 100%;
    min-height: 0;
    transition:
      opacity 0.4s,
      filter 0.4s;
  }

  .face.dim {
    opacity: 0.45;
    filter: grayscale(0.7);
  }

  .status {
    margin: 6px 0 10px;
    color: #e9c58a;
    letter-spacing: 0.15em;
    font-size: 12px;
    text-transform: uppercase;
  }

  .talk {
    width: min(760px, 100%);
    max-height: 30vh;
    overflow: hidden;
  }

  .talk p {
    margin: 0 0 6px;
  }

  .talk b {
    color: #f0a840;
    font-weight: 600;
  }

  .talk p.you b {
    color: #8fa6b3;
  }

  .widgets {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
    padding-top: 36px;
    overflow-y: auto;
  }

  section {
    padding: 12px 14px;
    border: 1px solid rgba(240, 170, 70, 0.18);
    border-radius: 12px;
    background: rgba(12, 22, 30, 0.7);
  }

  h2 {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    margin: 0 0 8px;
    color: #e9c58a;
    font-size: 11px;
    font-weight: 600;
    letter-spacing: 0.12em;
    text-transform: uppercase;
  }

  section p {
    margin: 0 0 5px;
    overflow-wrap: anywhere;
  }

  .big {
    font-size: 14px;
  }

  .when {
    color: #8fa6b3;
    font-size: 11px;
    font-weight: 400;
    letter-spacing: 0;
    text-transform: none;
  }

  .dim-text {
    color: #6f8592;
  }

  .bar {
    height: 6px;
    margin-bottom: 8px;
    overflow: hidden;
    border-radius: 3px;
    background: rgba(255, 255, 255, 0.08);
  }

  .bar span {
    display: block;
    height: 100%;
    background: linear-gradient(90deg, #c27a20, #f0c070);
    transition: width 0.6s;
  }

  .dot {
    display: inline-block;
    width: 7px;
    height: 7px;
    margin-right: 4px;
    border-radius: 50%;
    background: #52606a;
  }

  .dot.ok {
    background: #34d399;
  }

  .dot.bad {
    background: #f87171;
  }

  .dot.going {
    background: #f0a840;
  }

  @media (max-width: 760px) {
    .room {
      grid-template-columns: 1fr;
    }

    .widgets {
      display: none;
    }
  }
</style>
