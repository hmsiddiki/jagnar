<script lang="ts">
  // The real settings of tasks and reminders: the master starting by itself and the Mac restart
  // (PLAN-VOICE-HANDS 28, owner 2026-12-22; they sat on the tasks page before).
  import { gate } from "$lib/stores/gate.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { shownPlace } from "$lib/remote";
  import { ui } from "$lib/stores/ui.svelte";
  import { tasks, type ServiceState } from "$lib/stores/tasks.svelte";
  import { errorText } from "$lib/api";

  const place = $derived((void settings.machine, shownPlace()));

  /** T4: whether the shown machine's master starts by itself when the machine starts (Linux: nobody signed in). */
  let service = $state<ServiceState | null>(null);
  let serviceBusy = $state(false);
  let serviceError = $state("");
  // A Mac restarted from afar: its password, typed here and sent once (never kept).
  let restartOpen = $state(false);
  let restartPassword = $state("");
  let restartNote = $state("");

  async function restartMac(): Promise<void> {
    serviceBusy = true;
    serviceError = "";
    try {
      restartNote = (await tasks.restartMac(restartPassword)).note;
      restartOpen = false;
    } catch (e) {
      gate.ask(e);
      serviceError = errorText(e);
    }
    restartPassword = "";
    serviceBusy = false;
  }
  $effect(() => {
    void settings.machine;
    service = null;
    serviceError = "";
    const asked = settings.machine;
    void tasks.service().then((s) => {
      if (settings.machine === asked) service = s;
    });
  });

  async function setService(on: boolean): Promise<void> {
    serviceBusy = true;
    serviceError = "";
    try {
      service = await tasks.setService(on);
    } catch (e) {
      gate.ask(e);
      serviceError = errorText(e);
    }
    serviceBusy = false;
  }
</script>

<div class="tasks-settings">
  <h2>Tasks and reminders</h2>
  <p class="intro">
    What lets tasks and reminders work on {place} when nobody is at it. The lists themselves are on the
    <button type="button" class="link" onclick={() => ui.openOrganiser()}>Organiser page</button>. Email and text
    messages for a task are set up in
    <button type="button" class="link" onclick={() => ui.openSettings("notifications")}>Notifications</button>.
  </p>
  {#if service}
    <div class="service" class:on={service.on}>
      <span
        ><strong>{service.on ? "Starts by itself" : "Start at boot"}</strong>
        <span class="muted">{service.note}</span></span
      >
      {#if service.way !== "signin"}
        <span class="spacer"></span>
        <button
          type="button"
          class="btn"
          class:primary={!service.set}
          disabled={serviceBusy}
          onclick={() => void setService(!service?.set)}>{service.set ? "Turn off" : `Start ${place} at boot`}</button
        >
      {:else if !service.on}
        <button type="button" class="link" onclick={() => ui.openSettings("startup")}>Settings, Start-up</button>
      {/if}
      {#if service.platform === "macos" && !restartOpen}
        <button type="button" class="btn" disabled={serviceBusy} onclick={() => (restartOpen = true)}
          >Restart this Mac</button
        >
      {/if}
    </div>
    {#if restartOpen}
      <form
        class="service restart"
        onsubmit={(e) => {
          e.preventDefault();
          void restartMac();
        }}
      >
        <span class="muted"
          >Restarts {place}; with FileVault on it unlocks once by itself, so it comes back with nobody signed in. Its
          password is sent once and never kept.</span
        >
        <input type="password" autocomplete="off" placeholder="This Mac's password" bind:value={restartPassword} />
        <button type="submit" class="btn primary" disabled={serviceBusy || !restartPassword}>Restart</button>
        <button type="button" class="btn" onclick={() => ((restartOpen = false), (restartPassword = ""))}>Cancel</button
        >
      </form>
    {/if}
    {#if restartNote}<p class="muted">{restartNote}</p>{/if}
    {#if serviceError}<p class="error">{serviceError}</p>{/if}
  {/if}
</div>

<style>
  .tasks-settings {
    margin: 0 20px;
  }

  h2 {
    margin: 18px 0 4px;
    font-size: 16px;
  }

  .intro,
  .muted {
    color: var(--qx-text-secondary);
    font-size: 12.5px;
  }

  .error {
    color: var(--qx-status-failed);
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--qx-accent);
    font: inherit;
    cursor: pointer;
  }

  .btn {
    display: inline-flex;
    align-items: center;
    gap: 4px;
    height: 26px;
    padding: 0 9px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: var(--qx-bg-panel);
    color: var(--qx-text);
    font: inherit;
    cursor: pointer;
  }

  .btn.primary {
    background: var(--qx-accent);
    border-color: var(--qx-accent);
    color: #fff;
  }

  .spacer {
    flex: 1;
  }

  .service {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin: var(--qx-space-2) 0;
    padding: 6px var(--qx-space-2);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-card);
  }

  .service.restart input {
    flex: 1 1 180px;
  }

  .service.on {
    border-color: color-mix(in srgb, var(--qx-status-done, var(--qx-accent)) 50%, var(--qx-border));
  }
</style>
