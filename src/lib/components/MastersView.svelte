<script lang="ts">
  import { shownError } from "$lib/stores/linkState.svelte";
  /**
   * Servers (Milestone 16): Jagnar without a window on a Linux server or VPS, reached over SSH. Add a server,
   * connect, and add its folders as projects; they then work like this PC's projects. The sidebar lists one machine
   * at a time (24z3 Part A2); the switcher at the top of the sidebar (Part B) picks it. A shown master's own list
   * (migration M3b: the servers it connects to itself) is MachineServersView.
   */
  import Server from "@lucide/svelte/icons/server";
  import Plug from "@lucide/svelte/icons/plug";
  import Unplug from "@lucide/svelte/icons/unplug";
  import Trash2 from "@lucide/svelte/icons/trash";
  import FolderPlus from "@lucide/svelte/icons/folder-plus";
  import Pencil from "@lucide/svelte/icons/pencil";
  import { ask } from "$lib/stores/confirm.svelte";
  import { displayName, masters } from "$lib/stores/masters.svelte";
  import { COLORS, NAME_MAX, nameProblem, relayRoad } from "$lib/machineNames";
  import { settings, type MasterSettings } from "$lib/stores/settings.svelte";
  import IconButton from "./IconButton.svelte";
  import RelayChoice from "./RelayChoice.svelte";
  import RemoteAccessPanel from "./RemoteAccessPanel.svelte";
  import DataFolderPanel from "./DataFolderPanel.svelte";
  import MachineServersView from "./MachineServersView.svelte";
  import { switcher } from "$lib/stores/switcher.svelte";

  let name = $state("");
  let target = $state("");
  let program = $state("jagnar-master");
  let identity = $state("");
  let auto = $state(true);
  let formError = $state("");
  // 24rl A3: Jagnar's relay unless the code card names another one.
  let pairRelay = $state("");
  let pairCode = $state("");
  let pairName = $state("");
  let pairError = $state("");
  let pairing = $state(false);

  async function pairNow(e: SubmitEvent) {
    e.preventDefault();
    pairing = true;
    pairError = await masters.pair(pairRelay, pairCode, pairName);
    pairing = false;
    if (!pairError) pairCode = "";
  }
  let folder = $state<Record<string, string>>({});
  let folderError = $state<Record<string, string>>({});

  let adding = $state(false);

  async function add(e: SubmitEvent) {
    e.preventDefault();
    const t = target.trim();
    if (!t) {
      formError = "Give the server's SSH address, for example deploy@203.0.113.5 or an alias from your SSH config.";
      return;
    }
    const m: MasterSettings = {
      id: crypto.randomUUID(),
      // Empty: the machine's own computer name, from its first answer ("<name> (test)" for the test master here).
      name: name.trim(),
      target: t,
      program: program.trim() || "jagnar-master",
      identity: identity.trim(),
      autoConnect: auto,
    };
    adding = true;
    formError = await masters.add(m);
    adding = false;
    if (!formError) {
      name = "";
      target = "";
    }
  }

  /** The card being edited, and what is typed there. */
  let editing = $state<string | null>(null);
  let draft = $state({ name: "", target: "", program: "", identity: "" });
  let editError = $state("");
  let saving = $state(false);

  function startEdit(m: MasterSettings) {
    editing = m.id;
    draft = { name: m.name, target: m.target, program: m.program, identity: m.identity };
    editError = "";
  }

  async function saveEdit(e: SubmitEvent, id: string) {
    e.preventDefault();
    saving = true;
    editError = await masters.edit(id, draft);
    saving = false;
    if (!editError) editing = null;
  }

  /** Beside the name: how it is reached, unless the name is that address already (no name yet). */
  const reachedBy = (m: MasterSettings) =>
    m.relay
      ? relayRoad(masters.statusOf(m.id).direct)
      : m.target === "local"
        ? "this PC"
        : displayName(m) === m.target
          ? ""
          : m.target;

  /** A name kept from before the name rules (the same as another machine's, or "This PC"). */
  const nameIssue = (m: MasterSettings) => (m.name ? nameProblem(m.name, masters.namesBesides(m.id)) : "");

  async function remove(m: MasterSettings) {
    const ok = await ask(
      `Remove ${displayName(m)} from Jagnar on this computer? It leaves every window. Nothing on the server is changed.`,
      { title: "Remove server", okLabel: "Remove", cancelLabel: "Keep" },
    );
    if (ok) await masters.remove(m.id);
  }

  async function addFolder(m: MasterSettings) {
    const path = (folder[m.id] ?? "").trim();
    if (!path) return;
    const err = await masters.addFolder(m.id, path);
    folderError = { ...folderError, [m.id]: err };
    if (!err) folder = { ...folder, [m.id]: "" };
  }

  const count = (id: string) => masters.projectCount[id] ?? 0;
</script>

<div class="servers">
  <h2><Server size={16} /> Servers</h2>
  {#if switcher.shown}
    <DataFolderPanel />
    <RemoteAccessPanel />
    <MachineServersView machine={switcher.shown} />
  {:else}
    <p class="lead">
      Jagnar without a window on a Linux server or VPS. Picked in the switcher at the top of the sidebar, its projects
      work like this PC's: files, git, search, terminals and agents run on the server, and agent sessions keep going
      when this PC is off.
    </p>
    {#if shownError(masters.keepError)}<p class="error">{shownError(masters.keepError)}</p>{/if}

    <DataFolderPanel />
    <RemoteAccessPanel />

    {#each masters.list as m (m.id)}
      {@const st = masters.statusOf(m.id)}
      <section class="card">
        <header>
          <span class="dot {st.state}"></span>
          {#if m.color}<span class="swatch" style:background={m.color} title="Its colour"></span>{/if}
          <strong>{displayName(m)}</strong>
          {#if reachedBy(m)}<span class="muted">{reachedBy(m)}</span>{/if}
          <span class="spacer"></span>
          {#if st.state === "on"}
            <IconButton label="Disconnect" onclick={() => masters.disconnect(m.id)}><Unplug size={14} /></IconButton>
          {:else}
            <IconButton label="Connect" disabled={st.state === "connecting"} onclick={() => masters.connect(m)}>
              <Plug size={14} />
            </IconButton>
          {/if}
          <IconButton label="Edit" onclick={() => startEdit(m)}><Pencil size={14} /></IconButton>
          <IconButton label="Remove" onclick={() => remove(m)}><Trash2 size={14} /></IconButton>
        </header>
        {#if editing === m.id}
          <form class="add" onsubmit={(e) => saveEdit(e, m.id)}>
            <label>
              Name (empty: the server's own computer name)
              <input bind:value={draft.name} maxlength={NAME_MAX + 10} />
            </label>
            {#if !m.relay}
              <label>
                SSH address
                <input bind:value={draft.target} spellcheck="false" />
              </label>
              <label>
                Program on the server
                <input bind:value={draft.program} placeholder="jagnar-master" spellcheck="false" />
              </label>
              <label>
                SSH key file (optional)
                <input
                  bind:value={draft.identity}
                  placeholder="~/.ssh/id_ed25519 · empty: your SSH defaults"
                  spellcheck="false"
                />
              </label>
            {/if}
            {#if shownError(editError)}<p class="error">{shownError(editError)}</p>{/if}
            <div class="row">
              <button type="submit" class="btn primary" disabled={saving}>{saving ? "Connecting…" : "Save"}</button>
              <button type="button" class="btn" disabled={saving} onclick={() => (editing = null)}>Cancel</button>
            </div>
          </form>
        {:else if nameIssue(m)}
          <p class="error">{nameIssue(m)} Change the name so the two are never mixed up.</p>
        {/if}
        {#if st.state === "connecting"}<p class="muted">Connecting…</p>{/if}
        {#if st.state === "error"}<p class="error">{st.error}</p>{/if}
        {#if st.state === "on" && st.info}
          <p class="muted">
            {st.info.host || "server"} · {st.info.os}/{st.info.arch} · master {st.info.version} · {count(m.id)} project{count(
              m.id,
            ) === 1
              ? ""
              : "s"}
          </p>
          <form
            class="row"
            onsubmit={(e) => {
              e.preventDefault();
              addFolder(m);
            }}
          >
            <input
              value={folder[m.id] ?? ""}
              oninput={(e) => (folder = { ...folder, [m.id]: e.currentTarget.value })}
              placeholder="Folder on the server, for example /home/deploy/sites/shop"
              spellcheck="false"
            />
            <button type="submit" class="btn"><FolderPlus size={14} /> Add as project</button>
          </form>
          {#if folderError[m.id]}<p class="error">{folderError[m.id]}</p>{/if}
        {/if}
        <label class="check">
          <input
            type="checkbox"
            checked={m.autoConnect}
            onchange={(e) => masters.save({ ...m, autoConnect: e.currentTarget.checked })}
          />
          Connect when Jagnar starts
        </label>
        <div class="colors" role="group" aria-label="Its colour">
          <span class="muted">Colour</span>
          {#each COLORS as c (c)}
            <button
              type="button"
              class="color"
              class:picked={m.color === c}
              style:background={c}
              aria-label="Colour {c}"
              aria-pressed={m.color === c}
              onclick={() => masters.setColor(m.id, c)}
            ></button>
          {/each}
        </div>
      </section>
    {:else}
      <p class="muted">No servers yet.</p>
    {/each}

    <h3>Pair with someone else's computer through the relay</h3>
    <!-- PLAN-ACCOUNT-DEVICES 10: pairing is for other people's machines; your own join through the account. -->
    <p class="muted">
      For a computer that is not yours, such as a client's PC: on it, turn on remote access and press "Pair a device";
      type the code it shows here. Your own devices need no pairing: sign in to your Jagnar account on each one and they
      show up by themselves.
    </p>
    <form class="add" onsubmit={pairNow}>
      <label>
        Pairing code
        <input bind:value={pairCode} placeholder="K7QF-29MX-T4HD" spellcheck="false" />
      </label>
      <RelayChoice bind:value={pairRelay} />
      <label>
        This device's name (shown on the other computer)
        <input bind:value={pairName} placeholder="My laptop" maxlength={NAME_MAX + 10} />
      </label>
      {#if shownError(pairError)}<p class="error">{shownError(pairError)}</p>{/if}
      <button type="submit" class="btn primary" disabled={pairing || !pairCode.trim()}>
        {pairing ? "Pairing…" : "Pair and connect"}
      </button>
    </form>

    <h3>Add a server</h3>
    <form class="add" onsubmit={add}>
      <label>
        Name (empty: the server's own computer name)
        <input bind:value={name} placeholder="My VPS" maxlength={NAME_MAX + 10} />
      </label>
      <label>
        SSH address
        <input bind:value={target} placeholder="deploy@203.0.113.5 or an alias from ~/.ssh/config" spellcheck="false" />
      </label>
      <label>
        Program on the server
        <input bind:value={program} spellcheck="false" />
      </label>
      <label>
        SSH key file (optional)
        <input bind:value={identity} placeholder="~/.ssh/id_ed25519 · empty: your SSH defaults" spellcheck="false" />
      </label>
      <label class="check"><input type="checkbox" bind:checked={auto} /> Connect when Jagnar starts</label>
      {#if shownError(formError)}<p class="error">{shownError(formError)}</p>{/if}
      <button type="submit" class="btn primary" disabled={adding}>{adding ? "Connecting…" : "Add and connect"}</button>
    </form>

    <h3>Setting up a server</h3>
    <ol class="help">
      <li>
        Copy the <code>jagnar-master</code> program to the server (for example to <code>~/.local/bin</code>) and make it
        runnable: <code>chmod +x ~/.local/bin/jagnar-master</code>. Install <code>git</code>, and the agent (<code
          >claude</code
        >) if agents should run there.
      </li>
      <li>
        Sign-in uses your SSH keys, never a password typed into Jagnar: <code>ssh-copy-id deploy@your-server</code>,
        then check that <code>ssh deploy@your-server</code> works without a password. For another port, add an alias in
        <code>~/.ssh/config</code> and use the alias here.
      </li>
      <li>
        That is all: Jagnar starts the master's background service on first connect. To keep it running after the server
        restarts, run it as a user service: <code>systemctl --user enable --now jagnar-master</code> with a unit whose
        <code>ExecStart</code> is <code>%h/.local/bin/jagnar-master serve</code> (and
        <code>loginctl enable-linger</code>).
      </li>
      <li>
        To try it without a server, add a server with the SSH address <code>local</code>: the master program next to
        Jagnar runs on this PC with its own data.
      </li>
    </ol>
  {/if}
</div>

<style>
  .servers {
    height: 100%;
    overflow: auto;
    padding: var(--qx-space-3) var(--qx-space-4, 20px);
    font-size: var(--qx-text-small);
  }

  /* Shared with MachineServersView (a shown master's list), inside .servers only. */
  .servers :global {
    h2,
    h3 {
      display: flex;
      align-items: center;
      gap: 8px;
      margin: var(--qx-space-3) 0 var(--qx-space-2);
    }

    h2 {
      font-size: 15px;
    }

    h3 {
      font-size: 13px;
    }

    .lead,
    .muted {
      color: var(--qx-text-secondary);
    }

    .muted {
      margin: 4px 0;
    }

    .card {
      margin-bottom: var(--qx-space-2);
      padding: var(--qx-space-2) var(--qx-space-3);
      border: 1px solid var(--qx-border);
      border-radius: var(--qx-radius-card);
    }

    .card header {
      display: flex;
      align-items: center;
      gap: 8px;
    }

    .spacer {
      flex: 1;
    }

    .dot {
      width: 8px;
      height: 8px;
      border-radius: 50%;
      background: var(--qx-text-muted);
    }

    .swatch {
      width: 10px;
      height: 10px;
      border-radius: 3px;
    }

    .colors {
      display: flex;
      align-items: center;
      gap: 5px;
      margin-top: 6px;
    }

    .color {
      width: 16px;
      height: 16px;
      padding: 0;
      border: 2px solid transparent;
      border-radius: 4px;
      cursor: pointer;
    }

    .color.picked {
      border-color: var(--qx-text);
    }

    .dot.on {
      background: #2ea043;
    }

    .dot.connecting {
      background: #d29922;
    }

    .dot.error {
      background: #f85149;
    }

    .error {
      margin: 4px 0;
      color: var(--qx-status-failed);
    }

    .row {
      display: flex;
      gap: 6px;
      margin: 6px 0;
    }

    .add {
      display: grid;
      gap: 8px;
      max-width: 520px;
    }

    .add label:not(.check) {
      display: grid;
      gap: 3px;
      color: var(--qx-text-secondary);
    }

    input:not([type]) {
      flex: 1;
      min-width: 0;
      height: 28px;
      padding: 0 8px;
      border: 1px solid var(--qx-border);
      border-radius: var(--qx-radius-button);
      background: var(--qx-bg-window);
      color: var(--qx-text);
      font: inherit;
      user-select: text;
    }

    input:focus {
      outline: none;
      border-color: var(--qx-accent);
    }

    .check {
      display: flex;
      align-items: center;
      gap: 6px;
      margin-top: 4px;
      color: var(--qx-text-secondary);
    }

    .btn {
      display: inline-flex;
      align-items: center;
      gap: 5px;
      height: 28px;
      padding: 0 10px;
      border: 1px solid var(--qx-border);
      border-radius: var(--qx-radius-button);
      background: var(--qx-bg-panel);
      color: var(--qx-text);
      font: inherit;
      white-space: nowrap;
      cursor: pointer;
    }

    .btn.primary {
      justify-self: start;
      background: var(--qx-accent);
      border-color: var(--qx-accent);
      color: #fff;
    }

    .help {
      max-width: 720px;
      padding-left: 18px;
      color: var(--qx-text-secondary);
      line-height: 1.6;
    }

    code {
      padding: 0 4px;
      border-radius: 3px;
      background: var(--qx-bg-window);
      font-family: var(--qx-font-mono, monospace);
      user-select: text;
    }
  }
</style>
