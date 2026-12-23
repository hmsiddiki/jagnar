<script lang="ts">
  import { shownError } from "$lib/stores/linkState.svelte";
  /** The shown machine's remote access (Milestone 20; per machine since 24z3 D6), on the Servers page. */
  import MonitorSmartphone from "@lucide/svelte/icons/monitor-smartphone";
  import { ask } from "$lib/stores/confirm.svelte";
  import { connectedText, isDefaultRelay, limitText, remoteAccess, usageText } from "$lib/stores/remoteAccess.svelte";
  import { projects } from "$lib/stores/projects.svelte";
  import RelayChoice from "./RelayChoice.svelte";
  import GuardSettings from "./GuardSettings.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { ago } from "$lib/stores/git.svelte";
  import { placeTitle, shownPlace } from "$lib/remote";
  import { switcher } from "$lib/stores/switcher.svelte";
  import { qrShape } from "$lib/qr";

  let relay = $state(settings.value.remoteAccess.relay);
  let name = $state(settings.value.remoteAccess.name);
  let showLog = $state(false);

  let st = $derived(remoteAccess.status);
  let place = $derived((settings.machine, shownPlace()));
  let here = $derived(place === "this computer");

  // Another machine shown: its own relay address and name in the boxes.
  $effect(() => {
    void settings.machine;
    relay = settings.value.remoteAccess.relay;
    name = settings.value.remoteAccess.name;
    showLog = false;
  });
  let on = $derived(settings.value.remoteAccess.enabled);

  async function removeDevice(pairing: string, deviceName: string) {
    const ok = await ask(`Remove ${deviceName}? It can no longer reach ${place} until it pairs again.`, {
      title: "Remove device",
      okLabel: "Remove",
      cancelLabel: "Keep",
    });
    if (ok) await remoteAccess.removeDevice(pairing);
  }

  /** The device being renamed (its pairing) and the name typed so far. */
  let renaming = $state<string | null>(null);
  let newName = $state("");

  function startRename(pairing: string, deviceName: string) {
    renaming = pairing;
    newName = deviceName;
  }

  async function saveRename() {
    const pairing = renaming;
    if (!pairing) return;
    if (await remoteAccess.renameDevice(pairing, newName)) renaming = null;
  }

  /**
   * PLAN-ACCOUNT-DEVICES 10: the paired device whose projects are being chosen (its pairing), and the choice so far:
   * null for every project, else the project ids it may reach.
   */
  let choosing = $state<string | null>(null);
  let chosen = $state<string[] | null>(null);

  function startChoosing(pairing: string) {
    choosing = pairing;
    const limit = st?.limits?.[pairing];
    chosen = limit ? [...limit] : null;
  }

  function toggleProject(id: string, on: boolean) {
    const now = chosen ?? projects.list.map((p) => p.id);
    chosen = on ? [...new Set([...now, id])] : now.filter((x) => x !== id);
  }

  async function saveChoice() {
    const pairing = choosing;
    if (!pairing) return;
    if (await remoteAccess.limitDevice(pairing, chosen)) choosing = null;
  }

  function focusAll(el: HTMLInputElement) {
    el.focus();
    el.select();
  }

  /** The pairing code as a QR code the phone app scans (masters before mobile step 5 give no link). */
  let qr = $derived(st?.code && st.pair_link ? qrShape(st.pair_link) : null);

  async function openLog() {
    showLog = !showLog;
    if (showLog) await remoteAccess.loadActivity();
  }
</script>

<section class="panel">
  <h3><MonitorSmartphone size={14} /> {placeTitle(place)}: remote access</h3>
  {#if switcher.held}
    <!-- The shown machine cannot be reached (24z3 Part E): nothing here can be read or changed until it is back. -->
    <p class="muted">Not connected. Its remote access shows here once it is back.</p>
  {:else}
    <!-- PLAN-ACCOUNT-DEVICES 15: signed in = your devices connected; this switch only lets other people's computers in. -->
    <p class="muted">
      Your own signed-in devices always reach each other; this switch is for other people's computers. With it on, {place}
      can be reached through a relay by computers you pair. Everything between them is encrypted end to end; the relay only
      passes it on. Nothing is opened on {here ? "this computer's" : "its"} network.
    </p>
    <GuardSettings {here} />
    <div class="row">
      <input class="short" bind:value={name} placeholder={here ? "This computer's name" : "Its name on your devices"} />
    </div>
    <!-- 24rl A2: Jagnar's relay unless the user picks their own; nothing to type for the default. -->
    <RelayChoice bind:value={relay} />
    <div class="row">
      {#if on}
        <button
          type="button"
          class="btn"
          disabled={remoteAccess.busy}
          onclick={() => remoteAccess.set(true, relay, name)}
        >
          Save
        </button>
        <button
          type="button"
          class="btn"
          disabled={remoteAccess.busy}
          onclick={() => remoteAccess.set(false, relay, name)}
        >
          Turn off
        </button>
      {:else}
        <button
          type="button"
          class="btn primary"
          disabled={remoteAccess.busy}
          onclick={() => remoteAccess.set(true, relay, name)}>Turn on</button
        >
      {/if}
      {#if on && st}
        <span class="state" class:ok={st.connected}>{st.connected ? connectedText(st) : st.error || "Connecting…"}</span
        >
      {/if}
    </div>
    {#if shownError(remoteAccess.error)}<p class="error">{shownError(remoteAccess.error)}</p>{/if}
    {#if on && st?.connected}
      {@const share = usageText(st.usage)}
      {#if share.text}<p class="muted" class:warn={share.over}>{share.text}</p>{/if}
    {:else if on && st?.error}
      <!-- 24rl F5: nothing switches by itself (paired devices would have to pair again on another relay). -->
      <p class="muted">
        Trying again by itself. If this relay stays out of reach, a free relay or your own can be picked under Relay ·
        Change; devices then pair again there.
      </p>
    {/if}

    {#if on && st}
      <!-- PLAN-ACCOUNT-DEVICES 10: pairing is for other people's machines; your own join through the account. -->
      <p class="muted">
        Pairing is for someone else's computer, such as a client's PC. Your own devices need no pairing: sign in to your
        Jagnar account on each one and they find each other.
      </p>
      <!-- PLAN-ACCOUNT-DEVICES 13: what a pairing can reach, said plainly. -->
      <p class="muted">
        A paired computer with all projects can do anything you can on this computer (terminals, agents, settings, your
        other machines). Limited to chosen projects, it can read, change and version only those projects' files: no
        terminals, agents or commands here, and nothing in their .git folders.
      </p>
      <div class="row">
        <button type="button" class="btn" disabled={!st.connected} onclick={() => remoteAccess.pairStart()}>
          Pair a device
        </button>
        {#if st.code}
          <span class="code">{st.code[0]}</span>
          <span class="muted"
            >type this on the other device (Servers → Pair through the relay); good for {Math.ceil(st.code[1] / 60)} min,
            one try{#if !isDefaultRelay(st.relay)}; it is on your own relay
              <span class="addr">{st.relay}</span>: pick the same under Relay · Change there{/if}</span
          >
        {/if}
      </div>
      {#if qr}
        <div class="qr">
          <svg viewBox="0 0 {qr.size} {qr.size}" width="168" height="168" role="img" aria-label="Pairing QR code">
            <rect width={qr.size} height={qr.size} fill="#fff" />
            <path d={qr.d} fill="#000" />
          </svg>
          <span class="muted">On a phone: open the Jagnar app, Machines, Pair a computer, and scan this.</span>
        </div>
      {/if}

      {#if st.sessions.length}
        <div class="live">
          <strong>In use now:</strong>
          {#each st.sessions as s (s.session)}<span
              >{s.device} · {s.direct ? "direct on the home network" : "through the relay"} (since {ago(s.since)})</span
            >{/each}
          <button type="button" class="btn stop" onclick={() => remoteAccess.stop()}>Stop all</button>
        </div>
      {/if}

      <h4>Paired computers (other people's)</h4>
      {#each st.devices as [pairing, deviceName, added] (pairing)}
        <div class="device">
          {#if choosing === pairing}
            <div class="choose" role="group" aria-label="Projects {deviceName} may reach">
              <span>{deviceName} may reach:</span>
              <label
                ><input
                  type="checkbox"
                  checked={chosen === null}
                  onchange={(e) => (chosen = e.currentTarget.checked ? null : [])}
                /> All projects</label
              >
              {#each projects.list as p (p.id)}
                <label
                  ><input
                    type="checkbox"
                    checked={chosen === null || chosen.includes(p.id)}
                    onchange={(e) => toggleProject(p.id, e.currentTarget.checked)}
                  />
                  {p.name}</label
                >
              {/each}
              <span>
                <button type="button" class="link" onclick={saveChoice}>Save</button>
                <button type="button" class="link" onclick={() => (choosing = null)}>Cancel</button>
              </span>
            </div>
          {:else if renaming === pairing}
            <input
              class="rename"
              aria-label="Device name"
              maxlength="60"
              bind:value={newName}
              use:focusAll
              onkeydown={(e) => {
                if (e.key === "Enter") void saveRename();
                else if (e.key === "Escape") renaming = null;
              }}
            />
            <button type="button" class="link" onclick={saveRename}>Save</button>
            <button type="button" class="link" onclick={() => (renaming = null)}>Cancel</button>
          {:else}
            <span>{deviceName}</span>
            <span class="muted">paired {ago(added)} · {limitText(st.limits?.[pairing], projects.list)}</span>
            <button type="button" class="link" onclick={() => startChoosing(pairing)}>Projects</button>
            <button type="button" class="link" onclick={() => startRename(pairing, deviceName)}>Rename</button>
            <button type="button" class="link" onclick={() => removeDevice(pairing, deviceName)}>Remove</button>
          {/if}
        </div>
      {:else}
        <p class="muted">None yet.</p>
      {/each}

      <button type="button" class="link" onclick={openLog}>{showLog ? "Hide" : "Show"} activity</button>
      {#if showLog}
        <ul class="log">
          {#each remoteAccess.activity as a, i (i)}
            <li><span class="muted">{new Date(a.at * 1000).toLocaleString()}</span> {a.device}: {a.what}</li>
          {:else}
            <li class="muted">Nothing yet.</li>
          {/each}
        </ul>
      {/if}
    {/if}
  {/if}
</section>

<style>
  .panel {
    margin-bottom: var(--qx-space-3);
    padding: var(--qx-space-2) var(--qx-space-3);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-card);
  }

  h3,
  h4 {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 4px 0;
    font-size: 13px;
  }

  h4 {
    margin-top: 10px;
    font-size: 12px;
  }

  .muted {
    margin: 2px 0;
    color: var(--qx-text-secondary);
  }

  .error {
    color: var(--qx-status-failed);
  }

  .warn {
    color: var(--qx-warning);
  }

  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 8px;
    margin: 6px 0;
  }

  input {
    flex: 1;
    min-width: 200px;
    height: 28px;
    padding: 0 8px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: var(--qx-bg-window);
    color: var(--qx-text);
    font: inherit;
    user-select: text;
  }

  input.short {
    flex: 0 1 200px;
    min-width: 140px;
  }

  input:focus {
    outline: none;
    border-color: var(--qx-accent);
  }

  .btn {
    height: 28px;
    padding: 0 12px;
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

  .btn.stop {
    background: #9a3412;
    border-color: #9a3412;
    color: #fff;
  }

  .btn:disabled {
    opacity: 0.55;
    cursor: default;
  }

  .state {
    color: var(--qx-text-muted);
  }

  .state.ok {
    color: #2ea043;
  }

  .code {
    padding: 3px 10px;
    border-radius: 6px;
    background: var(--qx-bg-window);
    font-family: var(--qx-font-mono, monospace);
    font-size: 15px;
    letter-spacing: 1px;
    user-select: text;
  }

  .addr {
    font-family: var(--qx-font-mono, monospace);
    user-select: text;
    overflow-wrap: anywhere;
  }

  .live {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    padding: 6px 8px;
    border-radius: 6px;
    background: rgba(194, 65, 12, 0.15);
  }

  .device {
    display: flex;
    gap: 10px;
    align-items: baseline;
    padding: 3px 0;
  }

  .choose {
    display: flex;
    flex-direction: column;
    gap: 4px;
  }

  .choose label {
    display: flex;
    align-items: center;
    gap: 6px;
  }

  .choose input {
    flex: none;
    min-width: 0;
    height: auto;
  }

  .rename {
    width: 200px;
    padding: 2px 6px;
    font: inherit;
    color: var(--qx-text);
    background: var(--qx-bg-window);
    border: 1px solid var(--qx-border);
    border-radius: 4px;
  }

  .qr {
    display: flex;
    gap: 12px;
    align-items: center;
    margin: 6px 0;
  }

  /* The code keeps its white quiet border in dark themes too: cameras need light around it. */
  .qr svg {
    flex: none;
    border-radius: 4px;
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--qx-accent);
    font: inherit;
    cursor: pointer;
  }

  .log {
    max-height: 200px;
    overflow: auto;
    margin: 6px 0;
    padding-left: 16px;
  }
</style>
