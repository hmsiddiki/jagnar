<script lang="ts">
  /**
   * The voice check (docs/PLAN-VOICE-CHECK.md V6): about a minute, one step at a time. The helper measures the room,
   * the user's voice, its own voice from the speakers and the user talking over it; the results are said in words,
   * and Apply makes the changes (the system's microphone level only when its box is ticked: it changes the computer for
   * every app). Kept for this microphone + speaker pair.
   */
  import { voice, type VoiceSettings } from "$lib/stores/voice.svelte";
  import {
    CHECK_STEPS,
    applyPlan,
    changes,
    defaultPicks,
    stepResult,
    type CheckAdvice,
    type CheckNumbers,
  } from "$lib/voiceCheck";

  let { settings, onclose }: { settings: VoiceSettings; onclose: () => void } = $props();

  let phase = $state<"intro" | "step" | "results" | "applied">("intro");
  let idx = $state(0);
  let running = $state(false);
  let error = $state("");
  let results = $state<string[]>([]);
  let advice = $state<CheckAdvice[]>([]);
  let picks = $state<Set<number>>(new Set());
  let numbers = $state<CheckNumbers>({});
  let mic = $state("");
  let speaker = $state("");
  // For Undo: the level before and the settings before.
  let levelBefore = $state<number | null>(null);
  let levelText = $state("");
  let before = $state<Record<string, unknown>>({});

  let step = $derived(CHECK_STEPS[idx]);
  let changing = $derived(advice.filter(changes));

  async function start() {
    error = "";
    results = [];
    advice = [];
    levelText = "";
    levelBefore = null;
    try {
      await voice.check("reset");
      idx = 0;
      phase = "step";
    } catch (e) {
      error = String(e instanceof Error ? e.message : e);
    }
  }

  async function runStep() {
    running = true;
    error = "";
    try {
      const e = await voice.check(step.id);
      if (!e.ok) {
        error = String(e.msg ?? "That step did not work. Try it again.");
        return;
      }
      mic = String(e.mic ?? mic);
      speaker = String(e.speaker ?? speaker);
      results = [...results, stepResult(step.id, (e.numbers ?? {}) as CheckNumbers, String(e.heard ?? ""))];
      if (idx < CHECK_STEPS.length - 1) {
        idx += 1;
      } else {
        const a = await voice.check("advise");
        advice = (a.advice ?? []) as CheckAdvice[];
        numbers = (a.numbers ?? {}) as CheckNumbers;
        picks = defaultPicks(advice);
        phase = "results";
      }
    } catch (e) {
      error = String(e instanceof Error ? e.message : e);
    } finally {
      running = false;
    }
  }

  function toggle(i: number, on: boolean) {
    const next = new Set(picks);
    if (on) next.add(i);
    else next.delete(i);
    picks = next;
  }

  async function apply() {
    running = true;
    error = "";
    try {
      const plan = applyPlan(advice, picks);
      before = { noise: settings.noise, barge_in: settings.barge_in };
      if (plan.changeDb !== null) {
        const r = await voice.micLevel({ changeDb: plan.changeDb });
        if (r.ok) {
          levelBefore = Number(r.before_db);
          levelText = `Microphone level: ${Math.round(Number(r.before_db))} dB → ${Math.round(Number(r.after_db))} dB.`;
        } else {
          error = `The microphone level could not be changed: ${String(r.msg ?? "")}`;
        }
      }
      await voice.checkApply({ mic, speaker, values: plan.values, numbers });
      phase = "applied";
    } catch (e) {
      error = String(e instanceof Error ? e.message : e);
    } finally {
      running = false;
    }
  }

  async function undo() {
    running = true;
    try {
      if (levelBefore !== null) await voice.micLevel({ setDb: levelBefore });
      await voice.set(before as Partial<VoiceSettings>);
      levelText = "Put back as it was.";
      levelBefore = null;
      phase = "results";
    } catch (e) {
      error = String(e instanceof Error ? e.message : e);
    } finally {
      running = false;
    }
  }

  function close() {
    voice.checkOffer = null;
    onclose();
  }
</script>

<div class="check" role="region" aria-label="Voice check">
  <div class="head">
    <strong>Check my voice setup</strong>
    <button type="button" class="btn" onclick={close}>{phase === "applied" ? "Done" : "Not now"}</button>
  </div>

  {#if phase === "intro"}
    <p>
      About a minute: I listen to your room, to your voice, and to my own voice from your speakers, then set myself up
      for this microphone and speaker. Use the speakers you normally use.
    </p>
    <div><button type="button" class="btn primary" onclick={start}>Start</button></div>
  {:else if phase === "step"}
    <p class="muted">Step {idx + 1} of {CHECK_STEPS.length}: {step.title}</p>
    <p class="ask">{step.ask}</p>
    <div>
      <button type="button" class="btn primary" disabled={running} onclick={runStep}>
        {running ? (step.id === "echo" || step.id === "talk_over" ? "Talking…" : "Listening…") : "Go"}
      </button>
    </div>
  {/if}

  {#if results.length}
    <ul class="results">
      {#each results as r (r)}<li>{r}</li>{/each}
    </ul>
  {/if}

  {#if phase === "results"}
    {#if changing.length === 0}
      {#each advice as a (a.say)}<p>{a.say}</p>{/each}
    {:else}
      {#each advice as a, i (a.say)}
        {#if changes(a)}
          <label class="pick">
            <input type="checkbox" checked={picks.has(i)} onchange={(e) => toggle(i, e.currentTarget.checked)} />
            <span>
              {a.say}
              {#if a.system}<span class="muted">(a system setting: it changes this microphone for every app)</span>{/if}
            </span>
          </label>
        {:else}
          <p>{a.say}</p>
        {/if}
      {/each}
      <div class="pair">
        <button type="button" class="btn primary" disabled={running || picks.size === 0} onclick={apply}>Apply</button>
        <button type="button" class="btn" disabled={running} onclick={start}>Check again</button>
      </div>
    {/if}
    {#if levelText}<p class="muted">{levelText}</p>{/if}
  {:else if phase === "applied"}
    <p>Done. These settings are kept for this microphone and speaker, and come back whenever you use them.</p>
    {#if levelText}<p class="muted">{levelText}</p>{/if}
    <div class="pair">
      <button type="button" class="btn" disabled={running} onclick={start}>Check again</button>
      <button type="button" class="btn" disabled={running} onclick={undo}>Undo</button>
    </div>
  {/if}

  {#if error}<p class="warn" role="alert">{error}</p>{/if}
</div>

<style>
  .check {
    display: grid;
    gap: 10px;
    margin: 0 20px 12px;
    padding: 12px 14px;
    border: 1px solid var(--qx-accent, #3b82f6);
    border-radius: 8px;
    background: var(--qx-bg-raised);
    font-size: 12.5px;
  }

  .head,
  .pair {
    display: flex;
    gap: 8px;
    align-items: center;
    justify-content: space-between;
  }

  .pair {
    justify-content: flex-start;
  }

  p {
    margin: 0;
  }

  .ask {
    font-size: 13.5px;
  }

  .muted {
    color: var(--qx-text-secondary);
  }

  .warn {
    color: var(--qx-status-failed);
  }

  .results {
    margin: 0;
    padding-left: 18px;
    display: grid;
    gap: 4px;
  }

  .pick {
    display: flex;
    gap: 8px;
    align-items: flex-start;
    cursor: pointer;
  }
</style>
