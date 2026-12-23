<script lang="ts">
  /**
   * PLAN-ACCOUNT-DEVICES 18: the shown machine's guard, in Settings > Remote access. On This PC (or a server reached
   * over SSH) it changes with no code; for another of your devices the code from your authenticator app goes with the
   * change, and that machine checks it with jagnar.com itself.
   */
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { errorText } from "$lib/api";
  import { THIS_PC, callMaster, shownMachine } from "$lib/remote";
  import { settings } from "$lib/stores/settings.svelte";
  import { cleanCode, codeReady, guardText, type GuardMode, type GuardSetting } from "$lib/guard";

  let { here }: { here: boolean } = $props();

  let setting = $state<GuardSetting | null>(null);
  let mode = $state<GuardMode>("hours");
  let hours = $state(8);
  let code = $state("");
  let error = $state("");
  let busy = $state(false);

  const target = () => shownMachine() ?? THIS_PC;

  async function load() {
    error = "";
    try {
      const s = await callMaster<GuardSetting>(target(), "guard_status", {});
      setting = s;
      mode = s.mode;
      hours = s.hours;
    } catch (e) {
      setting = null;
      error = errorText(e);
    }
  }

  $effect(() => {
    void settings.machine;
    code = "";
    void load();
  });

  /** Another device's change needs a whole code first. */
  let ready = $derived(here || codeReady(code));

  async function change(args: Record<string, unknown>) {
    if (!ready) return;
    busy = true;
    error = "";
    try {
      const s = await callMaster<GuardSetting>(target(), "guard_set", here ? args : { ...args, code: cleanCode(code) });
      setting = s;
      mode = s.mode;
      hours = s.hours;
    } catch (e) {
      error = errorText(e);
    } finally {
      code = "";
      busy = false;
    }
  }

  function changeTime() {
    void change(mode === "hours" ? { mode, hours: Number(hours) } : { mode });
  }

  let twoStepOff = $derived(error.includes("account/two-step"));
</script>

<div class="guard">
  <h4>Ask for the authenticator code</h4>
  <p class="muted">
    When one of your other devices connects to {here ? "this computer" : "it"}, it gives the code from your
    authenticator app first. Needs two-step sign-in on your jagnar.com account.
  </p>
  {#if setting}
    <p class="state">{guardText(setting)}</p>
    {#if !here}
      <input
        class="code-box"
        bind:value={code}
        inputmode="numeric"
        autocomplete="one-time-code"
        maxlength="7"
        placeholder="6-digit code"
        aria-label="Code from your authenticator app, to change it from here"
      />
    {/if}
    <div class="row">
      <button type="button" class="btn" disabled={busy || !ready} onclick={() => change({ on: !setting?.on })}
        >{setting.on ? "Turn off" : "Turn on"}</button
      >
      <select bind:value={mode} aria-label="How long a code counts" disabled={busy}>
        <option value="every">Every connection</option>
        <option value="session">For the device's session</option>
        <option value="hours">For a set time</option>
      </select>
      {#if mode === "hours"}
        <input class="hours" type="number" min="1" max="720" bind:value={hours} aria-label="Hours" disabled={busy} />
        <span class="muted">hours</span>
      {/if}
      <button
        type="button"
        class="btn"
        disabled={busy || !ready || (mode === setting.mode && (mode !== "hours" || Number(hours) === setting.hours))}
        onclick={changeTime}>Save time</button
      >
    </div>
    {#if !here}<p class="muted small">
        Changing it from here needs a code, checked by that machine with jagnar.com.
      </p>{/if}
  {/if}
  {#if error}
    <p class="error small">{error}</p>
    {#if twoStepOff}
      <button type="button" class="btn" onclick={() => openUrl("https://jagnar.com/account/two-step")}
        >Turn on two-step sign-in</button
      >
    {/if}
  {/if}
</div>

<style>
  .guard {
    margin-top: var(--qx-space-3, 12px);
  }

  h4 {
    margin: 0 0 var(--qx-space-1, 4px);
    font-size: 0.95em;
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: var(--qx-space-2, 8px);
    margin: var(--qx-space-2, 8px) 0;
  }

  .code-box {
    width: 9em;
    letter-spacing: 0.15em;
  }

  .hours {
    width: 5em;
  }
</style>
