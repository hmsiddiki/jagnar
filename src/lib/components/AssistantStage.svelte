<script lang="ts">
  /**
   * The assistant's stage, shared by the panel's Assistant tab and the assistant's own window: one dark canvas the
   * whole width, Jagnar's face in the centre, a few widgets on the left (the plan run, reminders, tasks) and the
   * conversation on the right rolling up like the credits of a film (new lines come in at the bottom, old ones fade
   * out at the top; scrolling up reads them again).
   */
  import { tick, type Snippet } from "svelte";
  import type { TalkLine } from "$lib/stores/voice.svelte";
  import { tasks, clockText, whenText } from "$lib/stores/tasks.svelte";
  import type { FaceState } from "$lib/assistant/faceEngine";
  import type { RunGlance } from "$lib/assistant/window.svelte";
  import AssistantFace from "./AssistantFace.svelte";

  let {
    face,
    level = 0,
    dim = false,
    status,
    lines,
    run,
    showTasks = true,
    compact = false,
    empty,
  }: {
    face: FaceState;
    level?: number;
    dim?: boolean;
    status: string;
    lines: TalkLine[];
    run: RunGlance | null;
    /** The tasks widget too (the own window; the panel has room for two). */
    showTasks?: boolean;
    /** The panel: smaller type and gaps. */
    compact?: boolean;
    /** Shown in the credits while nothing was said yet. */
    empty?: Snippet;
  } = $props();

  let reminders = $derived(
    tasks.reminders
      .filter((t) => t.state === "on" && t.nextAt)
      .sort((a, b) => (a.nextAt ?? 0) - (b.nextAt ?? 0))
      .slice(0, compact ? 2 : 5),
  );
  let jobs = $derived(tasks.tasks.filter((t) => t.state !== "done").slice(0, 6));

  // The credits roll on to the newest line, unless the user scrolled up to read.
  let roll: HTMLDivElement | undefined = $state();
  let atBottom = true;
  $effect(() => {
    void lines.length;
    if (!atBottom || !roll) return;
    void tick().then(() => roll?.scrollTo({ top: roll.scrollHeight, behavior: "smooth" }));
  });
  function onScroll(): void {
    if (roll) atBottom = roll.scrollHeight - roll.scrollTop - roll.clientHeight < 24;
  }
</script>

<div class="stage" class:compact>
  <aside class="widgets">
    <section>
      <h2>Plan run <span class="when">{run ? run.file : ""}</span></h2>
      {#if run}
        <div class="bar"><span style:width="{run.total ? (run.done / run.total) * 100 : 0}%"></span></div>
        <p class="big">{run.done} of {run.total} steps · {run.running ? "running" : run.status}</p>
        {#if run.current}<p>Now: {run.current}</p>{/if}
        {#if run.message && !run.running && !compact}<p class="dim-text">{run.message}</p>{/if}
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
    {#if showTasks}
      <section>
        <h2>Tasks</h2>
        {#each jobs as t (t.id)}
          <p>
            <span class="dot" class:ok={t.lastOk === true} class:bad={t.lastOk === false} class:going={t.running}
            ></span>
            {t.title} <span class="when">{t.running ? "running" : whenText(t.schedule)}</span>
          </p>
        {:else}
          <p class="dim-text">No tasks.</p>
        {/each}
      </section>
    {/if}
  </aside>

  <main class="centre">
    <div class="face" class:dim><AssistantFace state={face} {level} /></div>
    <div class="status">{status}</div>
  </main>

  <div class="credits" bind:this={roll} onscroll={onScroll} role="log" aria-label="Conversation with Jagnar">
    {#if lines.length === 0}
      <div class="credit empty">{@render empty?.()}</div>
    {:else}
      <div class="pad"></div>
      {#each lines as l (l.at + l.who + l.text)}
        <div class="credit" class:you={l.who === "you"}>
          <span class="who">{l.who === "you" ? "You" : "Jagnar"}</span>
          <span class="text">{l.text}</span>
        </div>
      {/each}
    {/if}
  </div>
</div>

<style>
  .stage {
    display: grid;
    grid-template-columns: minmax(180px, 1fr) minmax(0, 2fr) minmax(200px, 1fr);
    gap: 24px;
    height: 100%;
    min-height: 0;
    padding: 24px;
    box-sizing: border-box;
    background: radial-gradient(ellipse at 50% 45%, #0b1820, #030608 70%);
    color: #d8e6ee;
    font:
      13px/1.45 system-ui,
      sans-serif;
  }

  .stage.compact {
    gap: 16px;
    padding: 10px 16px;
    font-size: 12px;
  }

  .widgets {
    display: flex;
    flex-direction: column;
    gap: 14px;
    justify-content: center;
    min-height: 0;
    overflow-y: auto;
  }

  .compact .widgets {
    gap: 8px;
  }

  section {
    padding: 12px 14px;
    border: 1px solid rgba(240, 170, 70, 0.18);
    border-radius: 12px;
    background: rgba(12, 22, 30, 0.7);
  }

  .compact section {
    padding: 8px 10px;
    border-radius: 10px;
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

  .compact h2 {
    margin-bottom: 4px;
    font-size: 10px;
  }

  section p {
    margin: 0 0 5px;
    overflow-wrap: anywhere;
  }

  .compact section p {
    margin-bottom: 2px;
  }

  .big {
    font-size: 14px;
  }

  .compact .big {
    font-size: 12.5px;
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

  .compact .bar {
    height: 4px;
    margin-bottom: 5px;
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

  .centre {
    display: flex;
    flex-direction: column;
    align-items: center;
    min-width: 0;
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
    margin-top: 6px;
    color: #e9c58a;
    letter-spacing: 0.15em;
    font-size: 12px;
    text-transform: uppercase;
    white-space: nowrap;
  }

  .compact .status {
    margin-top: 2px;
    font-size: 10px;
  }

  /* Film credits: centred, the newest at the bottom, the old ones fading out at the top. */
  .credits {
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
    overflow-y: auto;
    scrollbar-width: none;
    text-align: center;
    mask-image: linear-gradient(to bottom, transparent 0, #000 35%, #000 92%, transparent 100%);
  }

  .compact .credits {
    gap: 10px;
  }

  .credits::-webkit-scrollbar {
    display: none;
  }

  .pad {
    flex: none;
    height: 40%;
  }

  .credit {
    display: grid;
    flex: none;
    gap: 3px;
    animation: rise 0.9s ease-out;
  }

  .credit.empty {
    margin: auto 0;
    color: #8fa6b3;
    animation: none;
  }

  .who {
    color: #f0a840;
    font-size: 10px;
    font-weight: 600;
    letter-spacing: 0.25em;
    text-transform: uppercase;
  }

  .credit.you .who {
    color: #8fa6b3;
  }

  .text {
    white-space: pre-wrap;
    overflow-wrap: anywhere;
  }

  @keyframes rise {
    from {
      opacity: 0;
      transform: translateY(24px);
    }
  }

  @media (prefers-reduced-motion: reduce) {
    .credit {
      animation: none;
    }
  }

  /* Narrow: the face and the credits only. */
  @media (max-width: 700px) {
    .stage {
      grid-template-columns: minmax(0, 1fr) minmax(0, 1fr);
    }

    .widgets {
      display: none;
    }
  }
</style>
