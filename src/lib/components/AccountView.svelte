<script lang="ts">
  import { shownError } from "$lib/stores/linkState.svelte";
  /**
   * The central Jagnar account (Milestone 19), the shown machine's (migration M2: each machine keeps its own sign-in).
   * Optional; Jagnar works fully without it.
   */
  import UserRound from "@lucide/svelte/icons/user-round";
  import LoaderCircle from "@lucide/svelte/icons/loader-circle";
  import { account } from "$lib/stores/account.svelte";
  import { shownPlace, shownPlaceTitle } from "$lib/remote";
  import { switcher } from "$lib/stores/switcher.svelte";
  import { ask } from "$lib/stores/confirm.svelte";
  import type { Device } from "$lib/stores/account.svelte";
  import { settings } from "$lib/stores/settings.svelte";
  import { memoryDisk } from "$lib/stores/memoryDisk.svelte";
  import { setupLike } from "$lib/stores/setupLike.svelte";
  import SetupLike from "./SetupLike.svelte";
  import { openUrl } from "@tauri-apps/plugin-opener";

  let place = $derived((void switcher.shown, shownPlace()));
  let master = $derived(switcher.shown !== null);

  // O1-D: the account's devices, loaded when a signed-in account shows (and again for another shown machine).
  let signedIn = $derived(account.account ? `${switcher.shown ?? ""}|${account.account.user_id}` : "");
  $effect(() => {
    setupLike.close();
    if (signedIn) {
      void account.loadDevices();
      // PLAN-ACCOUNT-DEVICES 12: whether the account asks for an authenticator code at sign-in.
      void account.loadTwoStep();
      // O1-S: the account's other devices' set-ups, for the offer and "Set up like another device…".
      void setupLike.load();
    }
  });
  let settingUp = $state(false);

  let renaming = $state<string | null>(null);
  let newName = $state("");
  let renameError = $state("");

  function startRename(d: Device) {
    renaming = d.id;
    newName = d.name;
    renameError = "";
  }

  async function saveRename(id: string) {
    renameError = await account.renameDevice(id, newName);
    if (!renameError) renaming = null;
  }

  async function signOutDevice(d: Device) {
    const ok = await ask(
      `Sign ${d.name || "this device"} out of your Jagnar account? It stops using the account until it signs in again.`,
      {
        title: "Sign out a device",
        okLabel: "Sign out",
        cancelLabel: "Keep",
      },
    );
    if (ok) await account.signOutDevice(d.id);
  }

  // O1-M: after a sign-in, the offer to keep About me and Tools and models the same on every device.
  let memoryMode = $derived(settings.value.memoryDisk.mode);
  let memoryError = $state("");
  async function syncMemory() {
    memoryError = await memoryDisk.useAccount();
  }

  const when = (t: number) =>
    t ? new Date(t * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" }) : "not yet";
  const about = (d: Device) =>
    [
      d.system,
      d.kind === "server" ? "server" : "",
      d.version ? `Jagnar ${d.version}` : "",
      `last seen ${when(d.seen)}`,
      d.memory ? `memory synced ${when(d.memory)}` : "",
    ]
      .filter(Boolean)
      .join(" · ");
</script>

<div class="account">
  <h2>
    <UserRound size={16} /> Jagnar account{#if master}: {shownPlaceTitle()}{/if}
  </h2>

  {#if account.account}
    <div class="card">
      <p class="who">
        <strong>{account.account.name || "Signed in"}</strong>
        {#if account.account.email}<span class="muted">{account.account.email}</span>{/if}
      </p>
      <button type="button" class="btn" onclick={() => account.signOut()}>Sign out</button>
      {#if account.account.via === "password"}
        <p class="muted small">
          Signed in on {place} with an application password (jagnar-master login). Signing out takes {place} off your devices
          and removes that password on jagnar.com.
        </p>
      {:else}
        <p class="muted small">Signing out ends the sign-in of {place} at jagnar.com and takes it off your devices.</p>
      {/if}
      {#if account.twoStep}
        <p class="muted small">
          {#if account.twoStep.on}
            Two-step sign-in: on ({account.twoStep.backupLeft} backup code{account.twoStep.backupLeft === 1 ? "" : "s"} left).
          {:else}
            Two-step sign-in: off. This account can reach your machines, so a code from an authenticator app at sign-in
            keeps a stolen password out.
          {/if}
          <button type="button" class="link" onclick={() => account.twoStep && openUrl(account.twoStep.manage)}>
            {account.twoStep.on ? "Change on jagnar.com" : "Turn it on at jagnar.com"}
          </button>
        </p>
      {/if}
    </div>

    {#if settingUp || setupLike.card}
      <SetupLike
        onclose={() => {
          settingUp = false;
          setupLike.close();
          void setupLike.load();
        }}
      />
    {/if}

    <h3 class="devices-title">Your devices</h3>
    <p class="muted small">
      Every computer and server signed in to this account. Also on jagnar.com under Account, Devices.
    </p>
    {#if account.devices.length}
      <ul class="devices">
        {#each account.devices as d (d.id)}
          <li>
            <div class="device-main">
              {#if renaming === d.id}
                <form class="rename" onsubmit={(e) => (e.preventDefault(), saveRename(d.id))}>
                  <!-- svelte-ignore a11y_autofocus -->
                  <input bind:value={newName} maxlength="60" aria-label="New name" autofocus />
                  <button type="submit" class="btn small-btn">Save</button>
                  <button type="button" class="btn small-btn" onclick={() => (renaming = null)}>Cancel</button>
                </form>
                {#if renameError}<p class="error">{renameError}</p>{/if}
              {:else}
                <strong>{d.name || "Unknown device"}</strong>
                {#if d.this}<span class="this">This device</span>{/if}
              {/if}
              <span class="muted small">{about(d)}</span>
            </div>
            {#if renaming !== d.id}
              <button type="button" class="btn small-btn" onclick={() => startRename(d)}>Rename</button>
              {#if !d.this}
                <button type="button" class="btn small-btn" onclick={() => signOutDevice(d)}>Sign out</button>
              {/if}
            {/if}
          </li>
        {/each}
      </ul>
    {:else if !account.devicesError}
      <p class="muted small">Loading…</p>
    {/if}
    {#if shownError(account.devicesError)}<p class="error">{shownError(account.devicesError)}</p>{/if}

    {#if setupLike.copies.length && !settingUp && !setupLike.card}
      <p class="muted small">
        <button type="button" class="link" onclick={() => (settingUp = true)}>Set up like another device…</button>
      </p>
    {/if}

    <h3 class="devices-title">Synced memory</h3>
    {#if memoryMode === "account"}
      <p class="muted small">
        About me and Tools and models are synced through this account, sealed on your devices so jagnar.com cannot read
        them. Memory, Memory disk shows how it goes.
      </p>
    {:else if memoryMode === "off"}
      <p class="muted small">
        Keep About me and Tools and models the same on all your devices? They are sealed here first: jagnar.com keeps
        them but cannot read them. Nothing to type; your other devices ask, and you say Yes once.
      </p>
      <button type="button" class="btn primary" disabled={memoryDisk.busy} onclick={syncMemory}
        >Yes, sync my memory</button
      >
    {:else}
      <p class="muted small">
        {master ? place : "This computer"} syncs its memory through a {memoryMode === "folder" ? "folder" : "server"}.
        To use this account instead, choose it under Memory, Memory disk.
      </p>
    {/if}
    {#if shownError(memoryError)}<p class="error">{shownError(memoryError)}</p>{/if}
  {:else}
    <p class="lead">
      Sign in with your Jagnar account to reach your computers from anywhere, use the phone app and keep your settings
      with you. It is optional: the editor, agents, servers and memory all work without an account.
    </p>
    <button type="button" class="btn primary" disabled={account.waiting} onclick={() => account.signIn()}>
      Sign in
    </button>
    <p class="muted small">
      jagnar.com opens in your browser, where you sign in with Google, Microsoft or GitHub. Jagnar never sees your
      password. With two-step sign-in on, the site also asks there for the code from your authenticator app.{#if master}{" "}The
        browser opens on this computer; the sign-in is kept on {place}, not here.{/if}
    </p>
    {#if master}
      <p class="muted small">
        On a server you can also sign in from its terminal: <code>jagnar-master login</code>, with an application
        password made on jagnar.com under Machine passwords.
      </p>
    {/if}
  {/if}
  {#if shownError(account.error)}<p class="error">{shownError(account.error)}</p>{/if}
</div>

{#if account.waiting}
  <div class="backdrop">
    <div class="popup" role="dialog" aria-modal="true" aria-label="Signing in">
      <LoaderCircle size={22} class="spin" />
      <h3>Finish signing in in your browser</h3>
      <p class="muted">
        jagnar.com opened in your browser. Choose Google, Microsoft or GitHub there; this closes by itself when you are
        signed in.
      </p>
      <button type="button" class="btn" onclick={() => account.cancel()}>Cancel</button>
    </div>
  </div>
{/if}

<style>
  .account {
    height: 100%;
    overflow: auto;
    padding: var(--qx-space-3) var(--qx-space-4, 20px);
    font-size: var(--qx-text-small);
  }

  h2 {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: var(--qx-space-3) 0 var(--qx-space-2);
    font-size: 15px;
  }

  .lead,
  .muted {
    color: var(--qx-text-secondary);
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--qx-accent);
    cursor: pointer;
    font: inherit;
  }

  .lead {
    max-width: 560px;
  }

  .small {
    font-size: 11px;
  }

  .card {
    padding: var(--qx-space-2) var(--qx-space-3);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-card);
    max-width: 520px;
  }

  .who {
    display: flex;
    gap: 10px;
    align-items: baseline;
    margin: 0;
  }

  .btn {
    height: 30px;
    margin: 6px 0;
    padding: 0 16px;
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

  .btn:disabled {
    opacity: 0.6;
    cursor: default;
  }

  .error {
    color: var(--qx-status-failed);
  }

  .backdrop {
    position: fixed;
    inset: 0;
    z-index: 100;
    display: grid;
    place-items: center;
    background: rgba(0, 0, 0, 0.45);
  }

  .popup {
    display: grid;
    justify-items: center;
    gap: 6px;
    width: min(380px, 90vw);
    padding: var(--qx-space-4, 20px);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-card);
    background: var(--qx-bg-panel);
    text-align: center;
    font-size: var(--qx-text-small);
  }

  .popup h3 {
    margin: 4px 0 0;
    font-size: 14px;
  }

  .popup :global(.spin) {
    animation: spin 1s linear infinite;
    color: var(--qx-accent);
  }

  @keyframes spin {
    to {
      transform: rotate(360deg);
    }
  }

  .devices-title {
    margin: var(--qx-space-4, 20px) 0 2px;
    font-size: 13px;
  }

  .devices {
    max-width: 620px;
    margin: var(--qx-space-2) 0 0;
    padding: 0;
    list-style: none;
  }

  .devices li {
    display: flex;
    gap: 8px;
    align-items: center;
    padding: 8px 0;
    border-top: 1px solid var(--qx-border);
  }

  .device-main {
    display: flex;
    flex: 1;
    flex-direction: column;
    min-width: 0;
  }

  .this {
    width: fit-content;
    margin-top: 2px;
    padding: 0 6px;
    border-radius: 8px;
    background: var(--qx-accent);
    color: #fff;
    font-size: 10px;
  }

  .small-btn {
    height: 26px;
    margin: 0;
    padding: 0 10px;
  }

  .rename {
    display: flex;
    gap: 6px;
  }

  .rename input {
    width: 14em;
    padding: 2px 6px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: transparent;
    color: var(--qx-text);
    font: inherit;
  }
</style>
