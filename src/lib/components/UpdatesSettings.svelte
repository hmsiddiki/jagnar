<script lang="ts">
  /**
   * Settings → Updates (1b): the version, the update channel, a manual check, reload and restart. M8c: the shown
   * master's own update: the master looks, downloads and restarts itself; this page asks it and shows where it is, and
   * "Download updates by themselves" is that master's own setting. M8d: This PC's too, which is the whole install (the
   * app has no updater of its own any more).
   */
  import { updates } from "$lib/stores/updates.svelte";
  import { masterUpdate } from "$lib/stores/masterUpdate.svelte";
  import { switcher } from "$lib/stores/switcher.svelte";
  import { shownPlace } from "$lib/remote";
  import { ago } from "$lib/stores/git.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { platform } from "$lib/platform.svelte";
  import { keysFor } from "$lib/shortcuts";

  const up = masterUpdate;
  const pc = $derived(!switcher.shown);
  const where = $derived(switcher.shown ? shownPlace() : "this computer");

  const status = $derived.by(() => {
    switch (up.state) {
      case "checking":
        return "Looking for a newer version…";
      case "none":
        return up.noBuild || (pc ? "Jagnar is up to date." : "Jagnar is up to date there.");
      case "available":
        return `Jagnar ${up.version} is available.${up.error ? ` ${up.error}` : ""}`;
      case "downloading":
        return `Downloading ${up.version}… ${up.percent}%`;
      case "verifying":
        return pc
          ? `Checking ${up.version}: its signature.`
          : `Checking ${up.version}: its signature, and that it starts there.`;
      case "ready":
        return pc
          ? `${up.version} is ready. Restart to update: once no agent or plan run works here, Jagnar closes (unsaved text is kept), installs it and opens again.`
          : `${up.version} is ready. Restart to use it; the restart waits for work running there.`;
      case "waiting":
        // For a moment nothing is named yet (the running work is still being looked at).
        if (!up.waitingFor.trim()) return pc ? `Closing to install ${up.version}…` : `Restarting with ${up.version}…`;
        return `Update to ${up.version} waits: ${up.waitingFor} working. It goes in as soon as that ends; nothing is cut off.`;
      case "restarting":
        return pc ? `Closing to install ${up.version}…` : `Restarting with ${up.version}…`;
      case "error":
        return `The update check failed: ${up.error}`;
      default:
        return pc
          ? "Jagnar looks for a newer version two minutes after it starts, then every hour."
          : "It looks for a newer version two minutes after its start, then every hour.";
    }
  });

  const working = $derived(["checking", "downloading", "verifying", "waiting", "restarting"].includes(up.state));
  const failed = $derived(up.state === "error" || (!!up.error && up.state === "available"));
</script>

<h2>Updates</h2>
<p class="intro">
  New versions come from the <strong>dev</strong> channel, signed by the Jagnar team; a version with a wrong signature
  is refused.
  {#if pc}
    A newer version shows as a button in the status bar: click it to download, then restart to install. The restart
    waits for agents and plan runs working on this computer; nothing is cut off.
  {:else}
    These are {where}'s own updates: it looks for them itself, and does the download and the restart. A newer version
    shows as a button in the status bar while it is shown: click it to download, then restart to install.
  {/if}
</p>

<div class="card">
  <div class="row"><span class="muted">This version</span><strong>{up.current || updates.current || "…"}</strong></div>
  <div class="row"><span class="muted">Channel</span><span>{up.channel}</span></div>
  {#if up.checkedAt}
    <div class="row">
      <span class="muted">Last checked</span><span>{ago(Math.floor(up.checkedAt / 1000))}</span>
    </div>
  {/if}
  <p class="status" class:error={failed}>{status}</p>
  {#if up.state === "downloading"}
    <div class="bar"><span style:width="{up.percent}%"></span></div>
  {/if}
  {#if up.notes && ["available", "ready", "downloading", "verifying", "waiting"].includes(up.state)}
    <pre class="notes">{up.notes}</pre>
  {/if}
  <div class="actions">
    {#if up.state === "ready"}
      <button type="button" class="btn primary" onclick={() => up.restartToUpdate()}>Restart to update</button>
    {:else if up.state === "available"}
      <button type="button" class="btn primary" onclick={() => up.download()}>Download {up.version}</button>
    {:else}
      <button type="button" class="btn" disabled={working} onclick={() => up.check()}>Check now</button>
    {/if}
  </div>
  {#if up.note && !["available", "error"].includes(up.state)}
    <p class="status error">{up.note}</p>
  {/if}
</div>

<label class="auto">
  <input
    type="checkbox"
    checked={settings.value.updates.autoDownload}
    onchange={(e) => settings.set("updates", { ...settings.value.updates, autoDownload: e.currentTarget.checked })}
  />
  <span>
    <strong>Download updates by themselves</strong>
    {#if pc}
      <span class="muted"
        >On: a new version downloads by itself and waits for Restart to update; with no Jagnar window open, it goes in
        by itself once no agent or plan run is working. Off: it waits for your click in the status bar.</span
      >
    {:else}
      <span class="muted"
        >On: {where} puts a new version in by itself, once no agent or plan run is working there. Off: it only tells, here
        and in its terminal.</span
      >
    {/if}
  </span>
</label>

<h3>Reload and restart</h3>
<div class="card">
  <div class="row">
    <span>
      <strong>Reload the window</strong>
      <span class="muted"
        >The interface starts again; agents keep working in the background and terminals open again.</span
      >
    </span>
    <button type="button" class="btn" onclick={() => updates.reloadWindow()}
      >Reload <kbd>{keysFor("Ctrl+Shift+R", platform.isMac)}</kbd></button
    >
  </div>
  <div class="row">
    <span>
      <strong>Restart Jagnar</strong>
      <span class="muted">Closes and opens Jagnar again (asks first when an agent is still working).</span>
    </span>
    <button type="button" class="btn" onclick={() => updates.restart()}>Restart</button>
  </div>
</div>

<style>
  .auto {
    display: flex;
    gap: 10px;
    align-items: flex-start;
    margin: 12px 0 4px;
    cursor: pointer;
  }

  .auto > span {
    display: flex;
    flex-direction: column;
    gap: 2px;
  }

  h2 {
    margin: 18px 20px 4px;
    font-size: 16px;
  }

  h3 {
    margin: 22px 20px 8px;
    font-size: 13px;
  }

  .intro {
    margin: 0 20px 14px;
    color: var(--qx-text-secondary);
    font-size: 12.5px;
  }

  .card {
    display: grid;
    gap: 8px;
    margin: 0 20px;
    padding: 12px 14px;
    border: 1px solid var(--qx-border);
    border-radius: 8px;
    background: var(--qx-bg-raised);
    font-size: 12.5px;
  }

  .row {
    display: flex;
    gap: 12px;
    align-items: center;
    justify-content: space-between;
  }

  .row > span {
    display: grid;
    gap: 2px;
  }

  .muted {
    color: var(--qx-text-secondary);
  }

  .status {
    margin: 4px 0 0;
  }

  .status.error {
    color: var(--qx-danger, #e5534b);
  }

  .bar {
    height: 4px;
    overflow: hidden;
    border-radius: 2px;
    background: var(--qx-border);
  }

  .bar span {
    display: block;
    height: 100%;
    background: var(--qx-accent);
    transition: width 0.3s;
  }

  .notes {
    max-height: 160px;
    margin: 0;
    overflow: auto;
    color: var(--qx-text-secondary);
    font: inherit;
    white-space: pre-wrap;
  }

  .actions {
    display: flex;
    gap: 8px;
  }

  .btn {
    flex: none;
    padding: 5px 14px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: transparent;
    color: var(--qx-text);
    font: inherit;
    cursor: pointer;
  }

  .btn.primary {
    border-color: var(--qx-accent);
    background: var(--qx-accent);
    color: #fff;
  }

  .btn:disabled {
    opacity: 0.5;
    cursor: default;
  }

  kbd {
    margin-left: 6px;
    color: var(--qx-text-muted);
    font: inherit;
    font-size: 11px;
  }
</style>
