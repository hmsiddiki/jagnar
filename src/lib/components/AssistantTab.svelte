<script lang="ts">
  /**
   * The assistant tab in the bottom panel, beside the terminals (PLAN-ASSISTANT 5): the assistant's stage the whole
   * width (face in the centre, the plan run and reminders on the left, the conversation rolling like film credits on
   * the right). The panel opens on it by default (Settings, Layout); it never replaces a terminal and closes with its
   * own X.
   */
  import { voice } from "$lib/stores/voice.svelte";
  import { runner } from "$lib/stores/runner.svelte";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { ui } from "$lib/stores/ui.svelte";
  import { faceStateFor } from "$lib/assistant/faceEngine";
  import { openAssistantWindow, runGlance } from "$lib/assistant/window.svelte";
  import AssistantStage from "./AssistantStage.svelte";
  import ExternalLink from "@lucide/svelte/icons/external-link";

  let popError = $state("");
  function popOut(): void {
    popError = "";
    openAssistantWindow().catch(
      (e) => (popError = `Could not open the window: ${e instanceof Error ? e.message : String(e)}`),
    );
  }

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
    runner.running && mode !== "speaking" && mode !== "listening" ? "A plan is running" : (WORDS[mode] ?? mode),
  );
</script>

<div class="assistant-tab">
  <AssistantStage
    {face}
    {level}
    {heard}
    {thinking}
    dim={mode === "off" || mode === "muted"}
    {status}
    lines={voice.lines}
    {run}
    showTasks={false}
    compact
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
  <button type="button" class="pop" title="Open in its own window (full screen, any monitor)" onclick={popOut}>
    <ExternalLink size={13} /> Own window
  </button>
  {#if popError}<span class="pop-error">{popError}</span>{/if}
</div>

<style>
  .assistant-tab {
    position: relative;
    height: 100%;
    min-height: 0;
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

  .pop {
    position: absolute;
    top: 6px;
    right: 10px;
    display: flex;
    gap: 4px;
    align-items: center;
    padding: 3px 8px;
    border: 1px solid rgba(240, 170, 70, 0.3);
    border-radius: 6px;
    background: rgba(20, 30, 38, 0.7);
    color: #e9c58a;
    font-size: 11px;
    cursor: pointer;
  }

  .pop:hover {
    border-color: rgba(240, 170, 70, 0.8);
  }

  .pop-error {
    position: absolute;
    top: 34px;
    right: 10px;
    color: #f87171;
    font-size: 11px;
  }
</style>
