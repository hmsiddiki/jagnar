<script lang="ts">
  import { shownError } from "$lib/stores/linkState.svelte";
  /**
   * Memory disk settings and syncing (Milestone 18), on the Memory page: the shown machine's own (24z3 D6). On a
   * server or another computer the folder is one on that machine; a folder on a server is chosen on This PC for now
   * (the SSH address and key are This PC's).
   */
  import HardDrive from "@lucide/svelte/icons/hard-drive";
  import RefreshCw from "@lucide/svelte/icons/refresh-cw";
  import { ask, open } from "@tauri-apps/plugin-dialog";
  import { memoryDisk, withServer, type DiskVersion } from "$lib/stores/memoryDisk.svelte";
  import { settings, type MemoryDiskSettings } from "$lib/stores/settings.svelte";
  import { ago } from "$lib/stores/git.svelte";
  import { shownPlace } from "$lib/remote";

  let s = $derived(settings.value.memoryDisk);
  /** A master is shown: its own folders, never a dialog of This PC's. */
  let onMaster = $derived(settings.machine !== null);
  let place = $derived((settings.machine, shownPlace()));
  /** A disk the machine can sync with. */
  let hasDisk = $derived(
    (s.mode === "account" && memoryDisk.account?.state === "ready") ||
      (s.mode === "folder" && !!s.folder.trim()) ||
      (s.mode === "server" && !!s.target.trim() && !!s.serverDir.trim()),
  );
  let pass = $state("");
  let pass2 = $state("");
  let passError = $state("");
  let changingPass = $state(false);
  let versions = $state<DiskVersion[] | null>(null);
  let versionError = $state("");
  /** O1-M: the account's part. */
  let acctError = $state("");
  let recovery = $state("");
  let typedCode = $state("");
  let acct = $derived(memoryDisk.account);

  // Another machine shown: nothing typed or listed for the one before stays.
  $effect(() => {
    void settings.machine;
    pass = "";
    pass2 = "";
    passError = "";
    changingPass = false;
    versions = null;
    versionError = "";
    acctError = "";
    recovery = "";
    typedCode = "";
  });

  async function useAccount() {
    acctError = await memoryDisk.useAccount();
    versions = null;
  }

  async function showRecovery() {
    acctError = "";
    try {
      recovery = await memoryDisk.recoveryCode();
    } catch (e) {
      acctError = String(e);
    }
  }

  async function useCode(e: SubmitEvent) {
    e.preventDefault();
    acctError = await memoryDisk.useRecoveryCode(typedCode);
    if (!acctError) typedCode = "";
  }

  async function startOver() {
    const ok = await ask(
      "Start over with a new memory key? The synced memory on your Qanuvi account is deleted and this device writes its own again. Your other devices keep their memory and ask for the new key (say Yes in the Inbox here).",
      { title: "Start over", kind: "warning", okLabel: "Start over", cancelLabel: "Cancel" },
    );
    if (ok) acctError = await memoryDisk.startOver();
  }

  function set(patch: Partial<MemoryDiskSettings>) {
    settings.set("memoryDisk", withServer({ ...settings.value.memoryDisk, ...patch }, settings.value.masters));
    versions = null;
  }

  async function browse() {
    const picked = await open({ directory: true, multiple: false, title: "Folder for the memory disk" });
    if (typeof picked === "string") set({ folder: picked });
  }

  async function savePass(e: SubmitEvent) {
    e.preventDefault();
    if (pass !== pass2) {
      passError = "The two passphrases are not the same.";
      return;
    }
    passError = await memoryDisk.setPassphrase(pass);
    if (!passError) {
      pass = "";
      pass2 = "";
      changingPass = false;
      memoryDisk.auto();
    }
  }

  async function forgetPass() {
    const where = onMaster ? `on ${place}` : "on this computer";
    const ok = await ask(
      `Forget the passphrase ${where}? The memory disk stays as it is; syncing there stops until you enter the passphrase again.`,
      { title: "Forget passphrase", okLabel: "Forget", cancelLabel: "Keep" },
    );
    if (ok) passError = await memoryDisk.forgetPassphrase();
  }

  async function showVersions() {
    versionError = "";
    try {
      versions = await memoryDisk.versions();
    } catch (e) {
      versionError = String(e);
    }
  }

  async function restore(v: DiskVersion) {
    const when = new Date(v.at * 1000).toLocaleString();
    const ok = await ask(
      `Make the memory what it was on ${when}? Entries added since are deleted and changed ones go back, on every computer at their next sync. The memory as it is now stays on the disk as a version.`,
      { title: "Restore memory", kind: "warning", okLabel: "Restore", cancelLabel: "Cancel" },
    );
    if (!ok) return;
    versionError = await memoryDisk.restore(v.name);
    if (!versionError) await showVersions();
  }
</script>

<section class="disk">
  <h3><HardDrive size={14} /> Memory disk</h3>
  <p class="muted">
    An encrypted copy of your account memory (About me, Tools and models) that your computers share. This project
    entries never go on the disk: they stay on the computer that has the project. Each computer writes its own file;
    syncing takes in what the others changed. Without the passphrase the files cannot be read.
  </p>

  <div class="modes" role="radiogroup" aria-label="Where the memory is kept">
    <label
      ><input type="radio" checked={s.mode === "off"} onchange={() => set({ mode: "off" })} />
      {onMaster ? "Only on this machine" : "This computer only"}</label
    >
    <label><input type="radio" checked={s.mode === "account"} onchange={useAccount} /> Your Qanuvi account</label>
    <label><input type="radio" checked={s.mode === "folder"} onchange={() => set({ mode: "folder" })} /> A folder</label
    >
    {#if !onMaster || s.mode === "server"}
      <label>
        <input
          type="radio"
          checked={s.mode === "server"}
          disabled={onMaster}
          onchange={() => set({ mode: "server" })}
        /> A folder on a server
      </label>
    {/if}
  </div>
  {#if onMaster}
    <p class="muted">
      These are the memory disk settings of {place}, kept there; it syncs on its own every 10 minutes. A folder here is
      a folder on that machine. A folder on a server is chosen on This computer for now.
    </p>
  {/if}

  {#if s.mode === "folder"}
    <div class="row">
      <input
        value={s.folder}
        onchange={(e) => set({ folder: e.currentTarget.value })}
        placeholder={onMaster
          ? "A folder on that machine, for example /srv/qanuvi-memory"
          : "For example a folder inside Google Drive, Dropbox or OneDrive"}
        spellcheck="false"
      />
      {#if !onMaster}<button type="button" class="btn" onclick={browse}>Browse…</button>{/if}
    </div>
    <p class="muted">
      A folder that Google Drive, Dropbox or OneDrive keeps in sync shares the memory between your computers.
    </p>
  {:else if s.mode === "server"}
    <div class="row">
      <select value={s.server} onchange={(e) => set({ server: e.currentTarget.value })} aria-label="Server">
        <option value="">Choose a server…</option>
        {#each settings.value.masters as m (m.id)}<option value={m.id}>{m.name} ({m.target})</option>{/each}
      </select>
      <input
        value={s.serverDir}
        onchange={(e) => set({ serverDir: e.currentTarget.value })}
        placeholder="~/.qanuvi-memory"
        spellcheck="false"
        aria-label="Folder on the server"
      />
    </div>
    {#if settings.value.masters.length === 0}<p class="muted">Add your server on the Servers page first.</p>{/if}
  {/if}

  {#if s.mode === "account"}
    {#if !acct || acct.state === "starting"}
      <p class="muted">Turning it on…</p>
    {:else if acct.state === "ready"}
      <p class="muted">
        Synced with your Qanuvi account{acct.devices.length
          ? `, with ${acct.devices.join(", ")}`
          : ", no other device yet"}. It is sealed here with your account's memory key: the site keeps it but cannot
        read it. When another device signs in and turns this on, its question comes to the Inbox here; say Yes there.
      </p>
    {:else if acct.state === "asking"}
      <p class="note">
        Waiting for a Yes on one of your other devices: their Inbox asks for it now. They show the code
        <b>{acct.code}</b>; say Yes only if it is the same as here.
      </p>
    {:else if acct.state === "no-answer"}
      <p class="note">
        The other device said no, or the question ran out.
        <button type="button" class="link" onclick={async () => (acctError = await memoryDisk.askAgain())}
          >Ask again</button
        >
      </p>
    {:else if acct.state === "deleted"}
      <p class="note">
        Your synced memory was deleted on the website. This device kept its own memory.
        <button type="button" class="link" onclick={useAccount}>Start syncing anew</button>
      </p>
    {:else if acct.state === "signed-out"}
      <p class="note">Sign in to your Qanuvi account first (Settings, Account).</p>
    {:else if acct.state === "problem"}
      <p class="error">
        {shownError(acct.error)}
        <button type="button" class="link" onclick={async () => (acctError = await memoryDisk.checkAccount())}
          >Try again</button
        >
      </p>
    {/if}
    {#if acct && (acct.state === "asking" || acct.state === "no-answer")}
      <form class="row" onsubmit={useCode}>
        <input bind:value={typedCode} placeholder="Or type the recovery code" spellcheck="false" autocomplete="off" />
        <button type="submit" class="btn" disabled={!typedCode.trim()}>Use</button>
      </form>
      <p class="muted">
        No device has the key any more and no recovery code?
        <button type="button" class="link" onclick={startOver}>Start over…</button>
      </p>
    {/if}
    {#if acct?.state === "ready"}
      <p class="muted">
        {#if recovery}
          Recovery code: <code class="code">{recovery}</code> Keep it somewhere safe; it lets a device in when no other
          device can say Yes.
          <button type="button" class="link" onclick={() => (recovery = "")}>Hide</button>
        {:else}
          <button type="button" class="link" onclick={showRecovery}>Show the recovery code…</button> ·
          <button type="button" class="link" onclick={startOver}>Start over…</button>
        {/if}
      </p>
    {/if}
    {#if shownError(acctError)}<p class="error">{shownError(acctError)}</p>{/if}
  {/if}

  {#if s.mode !== "off" && (s.mode !== "account" || acct?.state === "ready")}
    {#if s.mode === "account"}
      <!-- The account's key needs nothing typed. -->
    {:else if memoryDisk.passphraseSaved && !changingPass}
      <p class="muted">
        {onMaster ? `Passphrase kept on ${place}.` : "Passphrase saved in this computer's credential store."}
        <button type="button" class="link" onclick={() => (changingPass = true)}>Change</button> ·
        <button type="button" class="link" onclick={forgetPass}>Forget</button>
      </p>
    {:else}
      <form class="row" onsubmit={savePass}>
        <input
          type="password"
          bind:value={pass}
          placeholder="Passphrase (at least 8 characters)"
          autocomplete="new-password"
        />
        <input type="password" bind:value={pass2} placeholder="Once more" autocomplete="new-password" />
        <button type="submit" class="btn primary">Save</button>
        {#if changingPass}<button type="button" class="btn" onclick={() => (changingPass = false)}>Cancel</button>{/if}
      </form>
      <p class="muted">Use the same passphrase on every computer. It cannot be recovered: keep it somewhere safe.</p>
      {#if shownError(passError)}<p class="error">{shownError(passError)}</p>{/if}
    {/if}

    <div class="row">
      <button
        type="button"
        class="btn primary"
        disabled={memoryDisk.busy || (s.mode !== "account" && !memoryDisk.passphraseSaved) || !hasDisk}
        onclick={() => memoryDisk.sync()}
      >
        <RefreshCw size={13} />
        {memoryDisk.busy ? "Syncing…" : "Sync now"}
      </button>
      <label class="check">
        <input type="checkbox" checked={s.auto} onchange={(e) => set({ auto: e.currentTarget.checked })} />
        {s.mode === "account"
          ? "Sync by itself (soon after a change here or on your other devices)"
          : "Sync by itself (at start-up, after changes, every 10 minutes)"}
      </label>
    </div>
    {#if shownError(memoryDisk.error)}<p class="error">{shownError(memoryDisk.error)}</p>{/if}
    {#if memoryDisk.last}
      {@const l = memoryDisk.last}
      <p class="muted">
        Last synced {ago(l.at)}: {l.written}
        {l.written === 1 ? "entry" : "entries"} on the disk from {onMaster ? place : "this computer"}{l.devices.length
          ? `; read ${l.devices.join(", ")}`
          : "; no other computer yet"}{l.merged.added || l.merged.changed || l.merged.deleted
          ? ` (${l.merged.added} new, ${l.merged.changed} changed, ${l.merged.deleted} deleted here)`
          : ""}.
      </p>
    {/if}

    <div class="row">
      <button type="button" class="link" disabled={!hasDisk} onclick={showVersions}>Earlier versions…</button>
    </div>
    {#if shownError(versionError)}<p class="error">{shownError(versionError)}</p>{/if}
    {#if versions}
      {#if versions.length === 0}<p class="muted">No earlier versions yet (one is kept at each sync, up to 10).</p>{/if}
      <ul class="versions">
        {#each versions as v (v.name)}
          <li>
            <span>{new Date(v.at * 1000).toLocaleString()}</span>
            <span class="muted">{ago(v.at)}</span>
            <button type="button" class="link" onclick={() => restore(v)}>Restore</button>
          </li>
        {/each}
      </ul>
    {/if}
  {/if}
</section>

<style>
  .disk {
    margin: var(--qx-space-3) 0;
    padding: var(--qx-space-2) var(--qx-space-3);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-card);
  }

  h3 {
    display: flex;
    align-items: center;
    gap: 8px;
    margin: 0 0 4px;
    font-size: 13px;
  }

  .muted {
    margin: 4px 0;
    color: var(--qx-text-secondary);
  }

  .note {
    margin: 4px 0;
    padding: 6px 8px;
    border-radius: var(--qx-radius-card);
    background: var(--qx-bg-raised);
  }

  .code {
    font-family: var(--qx-font-mono);
    user-select: all;
  }

  .error {
    margin: 4px 0;
    color: var(--qx-status-failed);
  }

  .modes,
  .row {
    display: flex;
    flex-wrap: wrap;
    align-items: center;
    gap: 10px;
    margin: 6px 0;
  }

  .modes label,
  .check {
    display: flex;
    align-items: center;
    gap: 5px;
    color: var(--qx-text-secondary);
  }

  .row input:not([type="checkbox"]) {
    flex: 1;
    min-width: 160px;
  }

  input:not([type="checkbox"]):not([type="radio"]),
  select {
    padding: 4px 8px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: var(--qx-bg-window);
    color: var(--qx-text);
    font: inherit;
    user-select: text;
  }

  input:focus,
  select:focus {
    outline: none;
    border-color: var(--qx-accent);
  }

  .btn {
    display: inline-flex;
    align-items: center;
    gap: 5px;
    height: 26px;
    padding: 0 10px;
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
    opacity: 0.5;
    cursor: default;
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--qx-accent);
    font: inherit;
    cursor: pointer;
  }

  .link:disabled {
    color: var(--qx-text-muted);
    cursor: default;
  }

  .versions {
    list-style: none;
    margin: 0;
    padding: 0;
  }

  .versions li {
    display: flex;
    gap: 10px;
    padding: 3px 0;
  }
</style>
