<script lang="ts">
  /**
   * PLAN-ASSISTANT 6c (owner 2026-12-20): the assistant as a layer in the main window over the right side (plan and
   * console), instead of a tab in the console. No extra window, no extra web process. Its size follows what goes on
   * (rules in $lib/assistant/layer.ts): Full (the whole right side, always solid: nothing behind shows through,
   * owner 2026-12-23), Docked (console size, bottom right), Mini (a corner card: orb and one
   * line, a click grows it), Hidden. It never covers the place being typed in and never takes the keyboard. Owner 2026-12-22: no click goes through it
   * and no click on it shrinks it (the plan's buttons showed through the glass and a click there shrank the face); it
   * gets smaller only by its own buttons or by voice. Full screen: a toggle button, Esc or the voice leaves it. A size picked with its own buttons
   * wins for the session; "Auto" gives the choice back.
   */
  import { fade } from "svelte/transition";
  import Maximize2 from "@lucide/svelte/icons/maximize-2";
  import PanelBottom from "@lucide/svelte/icons/panel-bottom";
  import Minimize2 from "@lucide/svelte/icons/minimize-2";
  import EyeOff from "@lucide/svelte/icons/eye-off";
  import Wand from "@lucide/svelte/icons/wand-sparkles";
  import ExternalLink from "@lucide/svelte/icons/external-link";
  import MonitorUp from "@lucide/svelte/icons/monitor-up";
  import Float from "@lucide/svelte/icons/picture-in-picture-2";
  import Expand from "@lucide/svelte/icons/expand";
  import Shrink from "@lucide/svelte/icons/shrink";
  import ChevronDown from "@lucide/svelte/icons/chevron-down";
  import Check from "@lucide/svelte/icons/check";
  import Eye from "@lucide/svelte/icons/eye";
  import { LIVE_NOTICE, liveLines, liveStatus } from "$lib/stores/liveMode";
  import { voice } from "$lib/stores/voice.svelte";
  import { followWords } from "$lib/voiceFollow";
  import { runner } from "$lib/stores/runner.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { ui, type OrganiserTab } from "$lib/stores/ui.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { faceStateFor } from "$lib/assistant/faceEngine";
  import { runGlance } from "$lib/assistant/window.svelte";
  import { assistantLayer as layer } from "$lib/assistant/layer.svelte";
  import type { LayerSize } from "$lib/assistant/layer";
  import AssistantStage from "./AssistantStage.svelte";
  import AssistantFace from "./AssistantFace.svelte";

  /** The console's height in the work pane (0 = no console shown). */
  let { consoleHeight }: { consoleHeight: number } = $props();

  $effect(() => {
    layer.consoleShown = consoleHeight > 0;
  });
  $effect(() => void tasks.show());

  let mode = $derived(voice.assistantMode);
  let face = $derived(faceStateFor(mode, runner.running));
  let level = $derived(mode === "speaking" ? Math.min(1, voice.outLevel * 1.6) : 0);
  /** The user's voice while it listens, and the moment it thinks: the head moves with them (6d). */
  let heard = $derived(mode === "listening" ? Math.min(1, voice.level * 1.6) : 0);
  let thinking = $derived(mode === "waiting");
  let run = $derived(runGlance(runner.run, runner.running));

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
    runner.running && mode !== "speaking" && mode !== "listening"
      ? run?.current
        ? `Plan run: ${run.current}`
        : "A plan is running"
      : liveStatus(voice.live) || (mode === "idle" && followWords(voice.chatFollow)) || (WORDS[mode] ?? mode),
  );
  /** Live mode (PLAN-LIVE-MODE step 6): the button starts or stops it; the red dot shows while it watches. */
  let liveOn = $derived(voice.live.state !== "off");
  async function toggleLive(): Promise<void> {
    if (liveOn) await voice.stopLive().catch((e) => (error = String(e)));
    else await voice.startLive();
  }

  let size = $derived(layer.size);
  // Docked covers the console below its own bar (its tabs and buttons stay in reach).
  let dockH = $derived(Math.max(160, (consoleHeight || 290) - 34));
  let askScreen = $derived(size === "mini" && layer.monitors > 1 && settings.value.assistantOtherScreen === "");
  let error = $state("");

  function own(nextScreen = false): void {
    error = "";
    layer
      .openOwn(nextScreen)
      .catch((e) => (error = `Could not open the window: ${e instanceof Error ? e.message : String(e)}`));
  }

  function answerScreen(yes: boolean): void {
    void settings.set("assistantOtherScreen", yes ? "yes" : "no");
    if (yes) own(true);
  }

  /** Owner 2026-12-22: the sizes sit in one menu behind a single button (too many buttons covered the header). */
  const SIZES: { size: LayerSize; label: string; icon: typeof Maximize2 }[] = [
    { size: "full", label: "Full: the whole right side", icon: Maximize2 },
    { size: "docked", label: "Docked: over the console", icon: PanelBottom },
    { size: "mini", label: "Mini: a small corner card", icon: Minimize2 },
  ];
  let menuOpen = $state(false);
  let menuEl: HTMLDivElement | undefined = $state();
  let sizeIcon = $derived(SIZES.find((p) => p.size === size)?.icon ?? Maximize2);
  let sizeTitle = $derived(
    `Size: ${layer.screenFull ? "full screen" : size}${layer.handPick ? "" : " (auto)"}. Click for Full, Docked, Mini, Auto or Full screen`,
  );

  function pickSize(p: LayerSize | null): void {
    menuOpen = false;
    if (layer.screenFull) void layer.fullScreen(false).catch(() => {});
    layer.pick(p);
  }

  function toggleScreen(): void {
    menuOpen = false;
    void layer
      .fullScreen(!layer.screenFull)
      .catch((e) => (error = `Could not change full screen: ${e instanceof Error ? e.message : String(e)}`));
  }

  /** A click outside the menu or Esc closes it. */
  function outside(e: PointerEvent): void {
    if (menuOpen && menuEl && !menuEl.contains(e.target as Node)) menuOpen = false;
  }

  // The bar never covers the header line: narrow, "Own window" shows only its icon, and the header stops before the
  // bar (its width goes to the stage as --strip-end).
  let layerW = $state(0);
  let toolsW = $state(0);
  let iconOnly = $derived(layerW > 0 && layerW < 600);

  /** A chip in the stage's small-space row: the plan, or the Organiser on that tab. */
  function openPlace(what: "plan" | OrganiserTab): void {
    if (what === "plan") ui.show("plan");
    else ui.openOrganiser(what);
    // owner 2026-12-22: the face gets out of the way of what was opened
    layer.opened();
  }

  /** PLAN-ASSISTANT 7: the face floats on top of everything (the layer hides until it comes back). */
  function floatOut(): void {
    error = "";
    layer.float().catch((e) => (error = `Could not float the face: ${e instanceof Error ? e.message : String(e)}`));
  }
</script>

<svelte:window
  onpointerdown={outside}
  onkeydown={(e) => {
    if (e.key === "Escape" && menuOpen) menuOpen = false;
  }}
/>

{#if size !== "hidden"}
  <div
    class="layer {size}"
    class:high={layer.spot === "high"}
    class:screen={layer.screenFull}
    style:--dock-h="{dockH}px"
    style:--strip-end="{toolsW ? toolsW + 22 : 18}px"
    bind:clientWidth={layerW}
    style:--console-h="{consoleHeight >= 9999 ? 0 : consoleHeight}px"
    transition:fade={{ duration: 220 }}
    role="complementary"
    aria-label="Jagnar assistant"
  >
    {#if size === "mini"}
      <div class="mini-card">
        <button type="button" class="grow" title="Show the assistant bigger" onclick={() => layer.grow()}>
          <span class="orb" aria-hidden="true"><AssistantFace state={face} {level} orbOnly /></span>
          <span class="line">{status}</span>
        </button>
        <button
          type="button"
          class="icon"
          title="Float: the face on top of everything, outside the window"
          aria-label="Float the face"
          onclick={floatOut}
        >
          <Float size={14} />
        </button>
        {#if settings.value.assistantOtherScreen === "yes" && layer.monitors > 1}
          <button type="button" class="icon" title="Move to the other screen" onclick={() => own(true)}>
            <MonitorUp size={14} />
          </button>
        {/if}
      </div>
      {#if askScreen}
        <div class="ask" transition:fade={{ duration: 160 }}>
          <span>Move to the other screen?</span>
          <button type="button" onclick={() => answerScreen(true)}>Yes</button>
          <button type="button" onclick={() => answerScreen(false)}>No</button>
        </div>
      {/if}
    {:else}
      <AssistantStage
        {face}
        {level}
        {heard}
        {thinking}
        dim={mode === "off" || mode === "muted"}
        {status}
        lines={liveLines(voice.lines, voice.live)}
        {run}
        talker={voice.talkerNow}
        showTasks={size === "full"}
        compact={size === "docked"}
        corners
        onopen={openPlace}
      >
        {#snippet empty()}
          {#if mode === "off"}
            <span>The voice is off.</span>
            <button type="button" class="setup" onclick={() => ui.openSettings("voice")}>Set up the voice</button>
          {:else}
            <span>Say "Hey Jagnar" or click Jagnar at the top of the sidebar. What you both say rolls here.</span>
          {/if}
        {/snippet}
      </AssistantStage>
      <div class="tools" bind:offsetWidth={toolsW}>
        <button
          type="button"
          class={iconOnly ? "icon live" : "text live"}
          class:on={liveOn}
          title={liveOn
            ? "Stop live mode (it stops hearing you and watching your screen)"
            : "Live mode: talk while Jagnar watches your screen (Google Gemini Live)"}
          aria-label={liveOn ? "Stop live mode" : "Start live mode"}
          aria-pressed={liveOn}
          onclick={toggleLive}
        >
          {#if voice.live.state === "watching" && !voice.live.paused}<span class="dot" aria-hidden="true"
            ></span>{:else}<Eye size={13} />{/if}{#if !iconOnly}{liveOn ? "Stop live" : "Live"}{/if}
        </button>
        <div class="size-menu" bind:this={menuEl}>
          <button
            type="button"
            class="icon"
            class:on={menuOpen}
            title={sizeTitle}
            aria-label="Size"
            aria-haspopup="menu"
            aria-expanded={menuOpen}
            onclick={() => (menuOpen = !menuOpen)}
          >
            {#if layer.screenFull}<Expand size={13} />{:else}{@const Icon = sizeIcon}<Icon size={13} />{/if}
            <ChevronDown size={11} />
          </button>
          {#if menuOpen}
            <div class="menu" role="menu" transition:fade={{ duration: 100 }}>
              {#each SIZES as p (p.size)}
                <button
                  type="button"
                  role="menuitemradio"
                  aria-checked={!layer.screenFull && layer.handPick === p.size}
                  onclick={() => pickSize(p.size)}
                >
                  <span class="mark"
                    >{#if !layer.screenFull && layer.handPick === p.size}<Check size={12} />{/if}</span
                  >
                  <p.icon size={13} />
                  {p.label}
                </button>
              {/each}
              <button
                type="button"
                role="menuitemradio"
                aria-checked={!layer.screenFull && !layer.handPick}
                onclick={() => pickSize(null)}
              >
                <span class="mark"
                  >{#if !layer.screenFull && !layer.handPick}<Check size={12} />{/if}</span
                >
                <Wand size={13} />
                Auto: follows what goes on
              </button>
              <button type="button" role="menuitemcheckbox" aria-checked={layer.screenFull} onclick={toggleScreen}>
                <span class="mark"
                  >{#if layer.screenFull}<Check size={12} />{/if}</span
                >
                {#if layer.screenFull}<Shrink size={13} />{:else}<Expand size={13} />{/if}
                Full screen <span class="note">(Esc leaves it)</span>
              </button>
            </div>
          {/if}
        </div>
        <button
          type="button"
          class="icon"
          title="Hide (the face icon in the title bar brings it back)"
          aria-label="Hide"
          onclick={() => layer.hide()}
        >
          <EyeOff size={13} />
        </button>
        <button
          type="button"
          class="icon"
          title="Float: the face on top of everything, outside the window"
          aria-label="Float the face"
          onclick={floatOut}
        >
          <Float size={13} />
        </button>
        <button
          type="button"
          class={iconOnly ? "icon" : "text"}
          title="Open in its own window (full screen, any monitor)"
          aria-label="Own window"
          onclick={() => own()}
        >
          <ExternalLink size={13} />{#if !iconOnly}Own window{/if}
        </button>
      </div>
    {/if}
    {#if voice.liveNoticeAsk}
      <div class="live-notice" role="dialog" aria-label="Live mode notice" transition:fade={{ duration: 140 }}>
        <p>{LIVE_NOTICE}</p>
        <div class="row">
          <button type="button" class="text" onclick={() => voice.declineLive()}>Not now</button>
          <button type="button" class="text" onclick={() => voice.startLive(true)}>Start live mode</button>
        </div>
      </div>
    {/if}
    {#if error || voice.liveError}<span class="error">{error || voice.liveError}</span>{/if}
  </div>
{/if}

<style>
  /* Inside the work pane, over the plan and the console. Size changes slide (the same box grows or shrinks). */
  .layer {
    position: absolute;
    right: 0;
    bottom: 0;
    z-index: 20;
    width: 100%;
    height: 100%;
    overflow: hidden;
    background: #030608;
    transition:
      width 0.35s ease,
      height 0.35s ease,
      right 0.35s ease,
      bottom 0.35s ease,
      border-radius 0.35s ease;
  }

  /* Full screen: the face fills the whole window, which fills the screen. */
  .layer.screen {
    position: fixed;
    inset: 0;
    width: 100%;
    height: 100%;
    z-index: 1000;
    border-radius: 0;
    background: #030608;
  }

  .layer.docked {
    width: min(560px, 60%);
    height: min(var(--dock-h), 100%);
    border-top-left-radius: 12px;
    box-shadow: 0 0 24px rgba(0, 0, 0, 0.45);
  }

  .layer.mini {
    right: 12px;
    bottom: 12px;
    width: 250px;
    height: 54px;
    border: 1px solid rgba(240, 170, 70, 0.35);
    border-radius: 12px;
    box-shadow: 0 6px 20px rgba(0, 0, 0, 0.45);
    overflow: visible;
  }

  /* Away from the place used last: the plan's bottom right corner, just above the console (no toolbar there). */
  .layer.mini.high {
    bottom: calc(var(--console-h) + 12px);
  }

  .mini-card {
    display: flex;
    align-items: center;
    height: 100%;
  }

  .grow {
    display: flex;
    flex: 1;
    gap: 8px;
    align-items: center;
    min-width: 0;
    height: 100%;
    padding: 0 10px 0 6px;
    border: 0;
    background: none;
    color: #d8e6ee;
    font:
      12px system-ui,
      sans-serif;
    text-align: left;
    cursor: pointer;
  }

  .orb {
    flex: none;
    width: 42px;
    height: 42px;
  }

  .line {
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  .ask {
    position: absolute;
    right: 0;
    bottom: calc(100% + 6px);
    display: flex;
    gap: 6px;
    align-items: center;
    padding: 6px 8px;
    border: 1px solid rgba(240, 170, 70, 0.35);
    border-radius: 8px;
    background: #071016;
    color: #d8e6ee;
    font:
      12px system-ui,
      sans-serif;
    white-space: nowrap;
  }

  .mini.high .ask {
    top: calc(100% + 6px);
    bottom: auto;
  }

  .tools {
    position: absolute;
    top: 6px;
    right: 10px;
    z-index: 2;
    display: flex;
    gap: 3px;
    align-items: center;
  }

  button.icon,
  button.text,
  .ask button {
    display: flex;
    gap: 4px;
    align-items: center;
    padding: 3px 6px;
    border: 1px solid rgba(240, 170, 70, 0.3);
    border-radius: 6px;
    background: rgba(7, 16, 22, 0.8);
    color: #e9c58a;
    font:
      11px system-ui,
      sans-serif;
    cursor: pointer;
  }

  button.icon:hover,
  button.text:hover,
  .ask button:hover,
  button.icon.on {
    border-color: rgba(240, 170, 70, 0.85);
  }

  .mini-card button.icon {
    margin-right: 8px;
  }

  .setup {
    justify-self: center;
    margin-top: 8px;
    padding: 4px 10px;
    border: 1px solid rgba(240, 170, 70, 0.4);
    border-radius: 6px;
    background: rgba(20, 30, 38, 0.7);
    color: #e9c58a;
    cursor: pointer;
  }

  .size-menu {
    position: relative;
  }

  .menu {
    position: absolute;
    top: calc(100% + 4px);
    right: 0;
    z-index: 3;
    display: grid;
    min-width: 220px;
    padding: 4px;
    border: 1px solid rgba(240, 170, 70, 0.35);
    border-radius: 8px;
    background: #071016;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.5);
  }

  .menu button {
    display: flex;
    gap: 7px;
    align-items: center;
    padding: 5px 8px;
    border: 0;
    border-radius: 5px;
    background: none;
    color: #d8e6ee;
    font:
      12px system-ui,
      sans-serif;
    text-align: left;
    white-space: nowrap;
    cursor: pointer;
  }

  .menu button:hover {
    background: rgba(240, 170, 70, 0.12);
    color: #e9c58a;
  }

  .menu .mark {
    display: inline-flex;
    width: 12px;
    color: #f0a840;
  }

  .menu .note {
    color: #8fa6b3;
  }

  button.live.on {
    border-color: rgba(248, 113, 113, 0.8);
    color: #fca5a5;
  }

  .dot {
    width: 9px;
    height: 9px;
    border-radius: 50%;
    background: #ef4444;
    box-shadow: 0 0 6px #ef4444;
    animation: live-pulse 1.6s ease-in-out infinite;
  }

  @keyframes live-pulse {
    50% {
      opacity: 0.45;
    }
  }

  .live-notice {
    position: absolute;
    top: 40px;
    right: 10px;
    z-index: 4;
    max-width: 360px;
    padding: 12px;
    border: 1px solid rgba(240, 170, 70, 0.45);
    border-radius: 8px;
    background: #071016;
    color: #d8e6ee;
    font:
      12px/1.45 system-ui,
      sans-serif;
    box-shadow: 0 8px 24px rgba(0, 0, 0, 0.5);
  }

  .live-notice p {
    margin: 0 0 10px;
  }

  .live-notice .row {
    display: flex;
    gap: 6px;
    justify-content: flex-end;
  }

  .error {
    position: absolute;
    top: 34px;
    right: 10px;
    color: #f87171;
    font-size: 11px;
  }

  @media (prefers-reduced-motion: reduce) {
    .layer {
      transition: none;
    }
    .dot {
      animation: none;
    }
  }
</style>
