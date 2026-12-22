<script lang="ts">
  /**
   * The assistant's stage, shared by the main window's assistant layer and the assistant's own window: one dark canvas the
   * whole width, Jagnar's face in the centre, a few widgets on the left (the plan run, reminders, tasks) and the
   * conversation on the right rolling up like the credits of a film (new lines come in at the bottom, old ones fade
   * out at the top; scrolling up reads them again).
   */
  import { tick, type Snippet } from "svelte";
  import type { TalkLine } from "$lib/stores/voice.svelte";
  import { tasks, clockText, whenText } from "$lib/stores/tasks.svelte";
  import type { FaceState } from "$lib/assistant/faceEngine";
  import type { RunGlance } from "$lib/assistant/window.svelte";
  import { stageChips, stageFit, talkRoom } from "$lib/assistant/layer";
  import type { OrganiserTab } from "$lib/stores/ui.svelte";
  import AssistantFace from "./AssistantFace.svelte";
  import AssistantRings from "./AssistantRings.svelte";

  let {
    face,
    level = 0,
    heard = 0,
    thinking = false,
    dim = false,
    status,
    lines,
    run,
    showTasks = true,
    compact = false,
    glass = false,
    corners = false,
    empty,
    talker = "",
    onopen,
  }: {
    face: FaceState;
    level?: number;
    /** The user's voice while it listens, and whether it is thinking: the head moves with them. */
    heard?: number;
    thinking?: boolean;
    dim?: boolean;
    status: string;
    lines: TalkLine[];
    run: RunGlance | null;
    /** The tasks widget too (the own window; the panel has room for two). */
    showTasks?: boolean;
    /** The panel: smaller type and gaps. */
    compact?: boolean;
    /** Glass (the main window's layer while the voice is quiet): see-through, clicks go through except on panels. */
    glass?: boolean;
    /** The main window's layer: the widgets sit in the bottom left corner, off the face (the own window has room
     *  around the face, so there they stay in the middle of the left side). */
    corners?: boolean;
    /** Shown in the credits while nothing was said yet. */
    empty?: Snippet;
    /** Who talks for the voice now, shortly ("Cloudflare"): a small tag at the face's top right; none when "". */
    talker?: string;
    /** A chip in the small-space row was clicked: show the plan or the Organiser on that tab (none: plain chips). */
    onopen?: (what: "plan" | OrganiserTab) => void;
  } = $props();

  // Owner 2026-12-22: in small spaces the cards covered the face and the talk. The stage measures itself and lays out
  // so nothing overlaps (rules in stageFit): big spaces as before, small ones a row of chips, the face and the talk.
  let w = $state(0);
  let h = $state(0);
  let fit = $derived(stageFit(w, h, compact));
  let slim = $derived(fit !== "wide");
  let chips = $derived(stageChips(fit, w, h, compact));
  let upcoming = $derived(tasks.reminders.filter((t) => t.state === "on" && t.nextAt).length);
  let openJobs = $derived(tasks.tasks.filter((t) => t.state !== "done").length);
  let planChip = $derived(run ? `${run.done}/${run.total} · ${run.running ? "running" : run.status}` : "none");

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

  /** The rings around the face turn faster while Jagnar listens, talks or works. */
  let busy = $derived(face === "talk" || face === "listen" || face === "task");

  // The own window's top strip: the clock, to the minute (owner 2026-12-21: no redraw every second); checked every
  // 5 s, the page only changes when the minute does.
  let now = $state(Date.now());
  $effect(() => {
    if (compact) return;
    const t = setInterval(() => (now = Date.now()), 5000);
    return () => clearInterval(t);
  });
  let clock = $derived(new Date(now).toLocaleTimeString([], { hour: "2-digit", minute: "2-digit" }));
  let day = $derived(new Date(now).toLocaleDateString([], { weekday: "short", day: "numeric", month: "short" }));
</script>

<div
  class="stage fit-{fit}"
  class:compact
  class:busy
  class:glass
  class:corners
  class:slim
  bind:clientWidth={w}
  bind:clientHeight={h}
  style:--talk-max="{talkRoom(fit, h)}px"
>
  <div class="gap" aria-hidden="true"></div>
  {#if !compact}
    <header class="strip">
      <span class="live"></span>
      <span class="strip-text"
        >JAGNAR <span class="sep">//</span> ONLINE <span class="sep">·</span>
        {day} <span class="clock">{clock}</span></span
      >
    </header>
  {/if}
  {#if chips}
    <nav class="chips" aria-label="Plan run, reminders and tasks">
      {#if talker}<span class="chip talker-chip" title="The model talking for the voice now">{talker}</span>{/if}
      {#each [{ what: "plan", label: "Plan", value: planChip }, { what: "reminders", label: "Reminders", value: upcoming }, { what: "tasks", label: "Tasks", value: openJobs }] as c (c.what)}
        {#if onopen}
          <button type="button" class="chip" onclick={() => onopen(c.what as "plan" | OrganiserTab)}>
            <b>{c.label}</b>
            {c.value}
          </button>
        {:else}
          <span class="chip"><b>{c.label}</b> {c.value}</span>
        {/if}
      {/each}
    </nav>
  {/if}
  <!-- Owner 2026-12-21: which model talks now (the one that answered last, else the one chosen). Owner 2026-12-22: at
       the stage's top left edge, never over the face; in the chips row when there is one. -->
  {#if talker && !chips}<div class="talker" title="The model talking for the voice now">{talker}</div>{/if}
  <aside class="widgets">
    <section>
      {#if onopen}<button
          type="button"
          class="card-link"
          aria-label="Open the plan"
          title="Open the plan"
          onclick={() => onopen("plan")}
        ></button>{/if}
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
      {#if onopen}<button
          type="button"
          class="card-link"
          aria-label="Open the reminders"
          title="Open the reminders"
          onclick={() => onopen("reminders")}
        ></button>{/if}
      <h2>Reminders</h2>
      {#each reminders as r (r.id)}
        <p><span class="when">{clockText(r.nextAt ?? 0)}</span> {r.title}</p>
      {:else}
        <p class="dim-text">No reminders coming.</p>
      {/each}
    </section>
    {#if showTasks}
      <section>
        {#if onopen}<button
            type="button"
            class="card-link"
            aria-label="Open the tasks"
            title="Open the tasks"
            onclick={() => onopen("tasks")}
          ></button>{/if}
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
    {#if compact}<div class="status side">{status}</div>{/if}
  </aside>

  <main class="centre">
    <div class="face" class:dim>
      <AssistantRings {busy} />
      <AssistantFace state={face} {level} {heard} {thinking} />
    </div>
    {#if !compact || slim}<div class="status">{status}</div>{/if}
  </main>

  <div class="credits" bind:this={roll} onscroll={onScroll} role="log" aria-label="Conversation with Jagnar">
    {#if lines.length === 0}
      <div class="credit empty">{@render empty?.()}</div>
    {:else}
      <div class="pad"></div>
      {#each lines as l (l.at + l.who + l.text)}
        <div class="credit" class:you={l.who === "you"}>
          <span class="who">{l.who === "you" ? "You" : "Jagnar"} ›</span>
          <span class="text">{l.text}</span>
        </div>
      {/each}
    {/if}
  </div>
</div>

<style>
  /* The face is a layer under the whole stage, sized by the height (about 63% of it in the own window); the narrow
     widgets column and the credits sit over its edges. */
  .stage {
    position: relative;
    /* Its layers stack inside it only: buttons laid over the stage (the tab's "Own window") stay on top. */
    isolation: isolate;
    display: grid;
    grid-template-columns: 220px minmax(0, 1fr) 280px;
    grid-template-areas: "widgets gap credits";
    gap: 24px;
    height: 100%;
    min-height: 0;
    padding: 24px;
    box-sizing: border-box;
    /* A faint tech grid under a dark glow. */
    background:
      radial-gradient(ellipse at 50% 45%, rgba(11, 24, 32, 0.6), #030608 72%),
      repeating-linear-gradient(0deg, rgba(95, 212, 255, 0.04) 0 1px, transparent 1px 32px),
      repeating-linear-gradient(90deg, rgba(95, 212, 255, 0.04) 0 1px, transparent 1px 32px), #030608;
    color: #d8e6ee;
    font:
      13px/1.45 system-ui,
      sans-serif;
  }

  .stage.glass {
    background:
      radial-gradient(ellipse at 50% 45%, rgba(11, 24, 32, 0.55), rgba(3, 6, 8, 0.82) 72%),
      repeating-linear-gradient(0deg, rgba(95, 212, 255, 0.04) 0 1px, transparent 1px 32px),
      repeating-linear-gradient(90deg, rgba(95, 212, 255, 0.04) 0 1px, transparent 1px 32px);
    backdrop-filter: blur(2px);
    pointer-events: none;
  }

  .stage.glass section,
  .stage.glass .credits,
  .stage.glass :global(button) {
    pointer-events: auto;
  }

  .stage.compact {
    grid-template-columns: 170px minmax(0, 1fr) 230px;
    gap: 16px;
    padding: 10px 16px;
    font-size: 12px;
  }

  .gap {
    grid-area: gap;
  }

  .widgets {
    z-index: 1;
    grid-area: widgets;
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

  .corners .widgets {
    justify-content: flex-end;
  }

  /* HUD panels: cut corners, a thin line and gold brackets at two corners. */
  section {
    position: relative;
    padding: 12px 14px;
    border: 1px solid rgba(95, 212, 255, 0.16);
    background:
      linear-gradient(#f0a840, #f0a840) top left / 12px 1.5px no-repeat,
      linear-gradient(#f0a840, #f0a840) top left / 1.5px 12px no-repeat,
      linear-gradient(#f0a840, #f0a840) bottom right / 12px 1.5px no-repeat,
      linear-gradient(#f0a840, #f0a840) bottom right / 1.5px 12px no-repeat,
      linear-gradient(135deg, rgba(14, 28, 38, 0.8), rgba(6, 12, 16, 0.65));
    clip-path: polygon(0 0, calc(100% - 10px) 0, 100% 10px, 100% 100%, 10px 100%, 0 calc(100% - 10px));
  }

  /* A card opens its page (the plan, or the Organiser's tab): the whole card is the button. */
  .card-link {
    position: absolute;
    inset: 0;
    z-index: 1;
    padding: 0;
    border: 0;
    background: none;
    cursor: pointer;
  }

  section:has(.card-link):hover {
    border-color: rgba(240, 168, 64, 0.45);
  }

  .compact section {
    padding: 7px 10px;
  }

  h2 {
    display: flex;
    justify-content: space-between;
    gap: 8px;
    margin: 0 0 8px;
    color: #e9c58a;
    font:
      600 10.5px/1.3 ui-monospace,
      "SF Mono",
      Menlo,
      monospace;
    letter-spacing: 0.14em;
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
    position: absolute;
    inset: 16px 0;
    display: flex;
    flex-direction: column;
    align-items: center;
    justify-content: center;
    pointer-events: none;
  }

  .compact .centre {
    inset: 4px 0;
  }

  .face {
    position: relative;
    /* the rings take the shorter side of this box (container units), so they never spill out of a narrow one */
    container-type: size;
    width: 100%;
    height: 86%;
    filter: grayscale(0); /* the same filter shape as when dimmed, so it blends back on every WebKit */
    transition:
      opacity 0.4s,
      filter 0.4s;
  }

  .compact .face {
    height: 100%;
  }

  /* Who talks now: a small tag at the stage's top left edge, under the header line (docked: in the corner). */
  .talker {
    position: absolute;
    top: 34px;
    left: 18px;
    z-index: 2;
    padding: 2px 9px;
    border: 1px solid rgba(95, 212, 255, 0.35);
    border-radius: 999px;
    background: rgba(5, 12, 20, 0.55);
    color: rgba(190, 235, 255, 0.9);
    font-size: 11px;
    letter-spacing: 0.04em;
    pointer-events: none;
  }

  /* Idle (owner 2026-12-21: little CPU while it rests): the live dot and the cursor stop where they are; the rings go
     on turning slowly and smoothly on their own layers. */
  .stage:not(.busy) .live,
  .stage:not(.busy) .status::after {
    animation-play-state: paused;
  }

  .strip {
    position: absolute;
    top: 12px;
    left: 18px;
    /* stops before the layer's buttons (they give their width), the text ends with "…" when short of room */
    right: var(--strip-end, 18px);
    overflow: hidden;
    z-index: 2;
    display: flex;
    gap: 8px;
    align-items: center;
    color: #8fb8c8;
    font:
      11px ui-monospace,
      "SF Mono",
      Menlo,
      monospace;
    letter-spacing: 0.14em;
  }

  .strip-text {
    min-width: 0;
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .strip .sep {
    color: #3c5866;
  }

  .strip .clock {
    color: #e9c58a;
  }

  .live {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: #34d399;
    box-shadow: 0 0 8px #34d399;
    animation: blink 2.4s ease-in-out infinite;
  }

  @keyframes blink {
    50% {
      opacity: 0.35;
    }
  }

  .status::before {
    content: "▸ ";
    color: #5fd4ff;
  }

  .status::after {
    content: "_";
    animation: blink 1.1s steps(1) infinite;
  }

  .face.dim {
    opacity: 0.45;
    filter: grayscale(0.7);
  }

  .status {
    margin-top: 6px;
    color: #e9c58a;
    letter-spacing: 0.18em;
    font:
      12px ui-monospace,
      "SF Mono",
      Menlo,
      monospace;
    text-transform: uppercase;
    white-space: nowrap;
  }

  .status.side {
    margin-top: 2px;
    font-size: 10px;
    letter-spacing: 0.12em;
    text-align: center;
  }

  /* Film credits: the newest at the bottom, the old ones fading out at the top. Owner 2026-12-21: only in the lower
     right corner, never over the face (the column used to start halfway up). */
  .credits {
    z-index: 1;
    grid-area: credits;
    align-self: end;
    max-height: 42%;
    display: flex;
    flex-direction: column;
    gap: 14px;
    min-height: 0;
    overflow-y: auto;
    scrollbar-width: none;
    text-align: center;
    mask-image: linear-gradient(to bottom, transparent 0, #000 30%, #000 100%);
  }

  .compact .credits {
    gap: 10px;
  }

  .credits::-webkit-scrollbar {
    display: none;
  }

  /* A few lines sit at the bottom; more push this to nothing and roll up. */
  .pad {
    flex: 1 0 0;
  }

  .credit.empty {
    margin-top: auto;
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
    font:
      600 10px ui-monospace,
      "SF Mono",
      Menlo,
      monospace;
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
    .credit,
    .live,
    .status::after {
      animation: none;
    }
  }

  /* Small spaces (owner 2026-12-22): no cards over the face; a thin row of chips, the face in its own area, the talk
     beside it ("side") or below it ("stack"). Nothing overlaps. */
  .stage.slim {
    grid-template-columns: minmax(0, 1fr);
    grid-template-rows: auto minmax(0, 1fr) auto;
    grid-template-areas: "chips" "face" "credits";
    gap: 10px;
    padding: 42px 16px 14px;
  }

  .stage.slim.fit-side {
    grid-template-columns: minmax(0, 1fr) minmax(160px, 40%);
    grid-template-rows: auto minmax(0, 1fr);
    grid-template-areas: "chips chips" "face credits";
  }

  .stage.slim.compact {
    gap: 8px;
    padding: 8px 14px 8px;
  }

  .slim .gap,
  .slim .widgets {
    display: none;
  }

  .slim .centre {
    position: relative;
    inset: auto;
    grid-area: face;
    min-height: 0;
  }

  .slim.compact .face {
    height: 84%;
  }

  .slim .credits {
    max-height: var(--talk-max, 20%);
  }

  /* Stacked: the talk is a small log at the bottom (owner 2026-12-22: half the page was the log, the face too small):
     one line per message with its speaker in front, smaller type, left aligned; older lines scroll up and fade. */
  .slim.fit-stack .credits {
    gap: 4px;
    font-size: 12px;
    line-height: 1.4;
    text-align: left;
    mask-image: linear-gradient(to bottom, transparent 0, #000 35%, #000 100%);
  }

  .slim.fit-stack .credit {
    display: block;
    animation-duration: 0.5s;
  }

  .slim.fit-stack .who {
    margin-right: 6px;
    font-size: 9px;
    letter-spacing: 0.18em;
  }

  .slim.fit-stack .credit.empty {
    text-align: center;
  }

  .slim.fit-side .credits {
    max-height: 100%;
  }

  .slim .status {
    max-width: 100%;
    overflow: hidden;
    text-overflow: ellipsis;
    font-size: 10.5px;
    letter-spacing: 0.12em;
  }

  .chips {
    z-index: 1;
    grid-area: chips;
    display: flex;
    flex-wrap: wrap;
    gap: 6px;
    min-width: 0;
    /* docked: the chips share the top line with the layer's buttons */
    padding-right: 0;
  }

  .compact .chips {
    padding-right: var(--strip-end, 0px);
  }

  .chip {
    display: inline-flex;
    gap: 5px;
    align-items: baseline;
    max-width: 100%;
    padding: 2px 9px;
    overflow: hidden;
    border: 1px solid rgba(95, 212, 255, 0.22);
    border-radius: 999px;
    background: rgba(6, 14, 20, 0.75);
    color: #d8e6ee;
    font:
      11px system-ui,
      sans-serif;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .compact .talker {
    top: 8px;
    left: 14px;
  }

  .talker-chip {
    border-color: rgba(95, 212, 255, 0.4);
    color: rgba(190, 235, 255, 0.9);
  }

  .chip b {
    color: #e9c58a;
    font-weight: 600;
  }

  button.chip {
    cursor: pointer;
  }

  button.chip:hover {
    border-color: rgba(240, 168, 64, 0.7);
  }

  .stage.glass .chip {
    pointer-events: auto;
  }
</style>
