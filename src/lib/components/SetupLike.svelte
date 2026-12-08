<script lang="ts">
  /**
   * Set up like my other device (O1-S), for the shown machine. Offered after sign-in, never forced: "No, I'll set it
   * up myself" leaves it a fresh install. Yes: pick the device, see what comes over (settings ticked, keys only when
   * ticked, missing tools to install, its local models with what fits here), copy it once, then install what was
   * ticked one by one (each install's command is shown first and runs in a terminal on the machine), and say what is
   * left that only the user can do.
   */
  import { onMount } from "svelte";
  import { routed as invoke, shownPlace } from "$lib/remote";
  import { api, errorText } from "$lib/api";
  import { ask } from "$lib/stores/confirm.svelte";
  import { shownError } from "$lib/stores/linkState.svelte";
  import TerminalView from "./TerminalView.svelte";
  import ClaudeCodeSetup from "./ClaudeCodeSetup.svelte";
  import { brain } from "$lib/stores/brain.svelte";
  import { guides } from "$lib/stores/guides.svelte";
  import { memoryDisk } from "$lib/stores/memoryDisk.svelte";
  import { settings, type ModelProvider } from "$lib/stores/settings.svelte";
  import {
    setupLike,
    needsKey,
    copyLabel,
    SETTING_LABELS,
    TOOL_NAMES,
    TOOL_ORDER,
    type SetupApplied,
    type SetupPreview,
  } from "$lib/stores/setupLike.svelte";

  let { onclose }: { onclose: () => void } = $props();

  type Step = "pick" | "key" | "review" | "work" | "done";
  let step = $state<Step>("pick");
  let place = $state(shownPlace());
  let file = $state(setupLike.copies[0]?.file ?? "");
  let preview = $state<SetupPreview | null>(null);
  let error = $state("");
  let busy = $state("");
  let withSettings = $state(true);
  let withKeys = $state(false);
  let tools = $state<Record<string, boolean>>({});
  let models = $state<Record<string, boolean>>({});
  let freeRam = $state<number | null>(null);
  let applied = $state<SetupApplied | null>(null);
  /** The tool installing in the terminal below. */
  let installing = $state<{ tool: string; line: string; ended: boolean } | null>(null);
  let results = $state<string[]>([]);
  let left = $state<string[]>([]);
  let waitTimer: ReturnType<typeof setInterval> | undefined;

  onMount(() => () => clearInterval(waitTimer));

  const chosen = $derived(setupLike.copies.find((c) => c.file === file));
  const sizeOf = (name: string) => guides.catalogue.find((m) => m.name === name)?.sizeGb;
  const fits = (name: string) => {
    const size = sizeOf(name);
    return size === undefined || freeRam === null || size <= freeRam - 2;
  };

  async function choose() {
    error = "";
    busy = "Reading its set-up…";
    try {
      preview = await setupLike.preview(file);
      prepare();
    } catch (e) {
      const t = errorText(e);
      if (!needsKey(t)) {
        error = t;
        return;
      }
      // The copy is sealed with the account's memory key: get it first, one Yes on a device that has it.
      step = "key";
      const why = await memoryDisk.useAccount();
      if (why) error = why;
      clearInterval(waitTimer);
      waitTimer = setInterval(() => void waitForKey(), 5000);
    } finally {
      busy = "";
    }
  }

  async function waitForKey() {
    await memoryDisk.checkAccount();
    if (memoryDisk.account?.state !== "ready") return;
    clearInterval(waitTimer);
    try {
      preview = await setupLike.preview(file);
      prepare();
    } catch (e) {
      error = errorText(e);
    }
  }

  async function prepare() {
    if (!preview) return;
    tools = Object.fromEntries(preview.missing.map((t) => [t, true]));
    const room = await invoke<[number, number] | null>("machine_room").catch(() => null);
    freeRam = room ? room[0] : null;
    models = Object.fromEntries(preview.localModels.map((m) => [m, fits(m)]));
    step = "review";
  }

  async function no() {
    setupLike.no();
    onclose();
  }

  async function go() {
    if (!preview) return;
    error = "";
    step = "work";
    busy = "Copying the settings…";
    try {
      applied = await setupLike.apply(file, withSettings, withKeys);
      results = [
        withSettings ? `${applied.settings} settings copied from ${preview.name}.` : "Settings left as they are here.",
      ];
      if (applied.keys.length) results.push(`Keys kept here for ${applied.keys.join(", ")}.`);
      for (const p of applied.keyProblems) left.push(`Key not kept: ${p}`);
    } catch (e) {
      error = errorText(e);
      busy = "";
      return;
    }
    busy = "";
    await nextInstall();
  }

  /** The next ticked tool (not Claude Code: its own card below does install and sign-in). */
  async function nextInstall() {
    const tool = TOOL_ORDER.find((t) => t !== "claude" && tools[t]);
    if (!tool) return localModels();
    tools = { ...tools, [tool]: false };
    const name = TOOL_NAMES[tool] ?? tool;
    try {
      const plan = await invoke<{ line: string; admin: boolean }>("setup_install_plan", { tool });
      const lines = [`Install ${name} on ${place}? It runs:`, plan.line];
      if (plan.admin)
        lines.push(`Windows asks for permission on ${place}'s own screen: someone there has to click Yes.`);
      if (!(await ask(lines.join("\n\n"), { title: `Install ${name}`, okLabel: "Install" }))) {
        left.push(`${name} is not installed (skipped).`);
        return nextInstall();
      }
      installing = { tool, line: plan.line, ended: false };
    } catch (e) {
      const t = errorText(e);
      left.push(t.startsWith("link:") ? `Install ${name} by hand from ${t.slice(5)}.` : `${name}: ${t}`);
      return nextInstall();
    }
  }

  async function installEnded(code: number | null) {
    const job = installing;
    if (!job) return;
    installing = { ...job, ended: true };
    const name = TOOL_NAMES[job.tool] ?? job.tool;
    if (code === 0) results.push(`${name} installed.`);
    else left.push(`${name} was not installed${code !== null ? ` (exit code ${code})` : ""}.`);
  }

  async function afterInstall() {
    installing = null;
    await nextInstall();
  }

  async function localModels() {
    const wanted = Object.entries(models)
      .filter(([, on]) => on)
      .map(([m]) => m);
    const p = settings.value.brain.providers.find((x) => x.id === "ollama") as ModelProvider | undefined;
    if (wanted.length && p) {
      busy = "Starting Ollama…";
      await brain.find(p);
      for (const m of wanted) {
        if (brain.found[p.id]?.some((x) => x.name === m)) continue;
        busy = `Downloading ${m}${sizeOf(m) ? ` (${sizeOf(m)} GB)` : ""}…`;
        if (await guides.pull(p, m)) results.push(`${m} downloaded.`);
        else left.push(`${m} was not downloaded: ${guides.pullError[m] ?? "it did not work"}.`);
      }
      busy = "";
    }
    for (const m of Object.keys(models).filter((m) => !models[m])) left.push(`${m} is not on ${place} (not ticked).`);
    if (preview?.missing.includes("omniroute") || settings.value.brain.providers.some((x) => x.id === "omniroute"))
      left.push("Connect your providers in OmniRoute (Settings, Models and providers): each sign-in is done here.");
    step = "done";
  }
</script>

<section class="like">
  {#if step === "pick"}
    <h3>Set {place} up like another device?</h3>
    <p class="muted">
      Copies another device's settings, models and providers once, and offers to install what is missing here. Each
      device keeps its own settings after that. Projects, folders, servers and sign-ins stay as they are.
    </p>
    {#each setupLike.copies as c (c.file)}
      <label class="pick">
        <input type="radio" bind:group={file} value={c.file} />
        <span><b>{copyLabel(c)}</b> <span class="muted">{c.system}</span></span>
      </label>
    {/each}
    <div class="row">
      <button type="button" class="btn primary" disabled={!file || !!busy} onclick={choose}>
        Yes, set it up like {chosen ? copyLabel(chosen) : "that device"}
      </button>
      <button type="button" class="btn" onclick={no}>No, I'll set it up myself</button>
    </div>
  {:else if step === "key"}
    <h3>One Yes on {chosen ? copyLabel(chosen) : "your other device"}</h3>
    <p class="muted">
      Its set-up is sealed with your account's key (jagnar.com cannot read it). {chosen
        ? copyLabel(chosen)
        : "The other device"}'s Inbox asks for it now.
      {#if memoryDisk.account?.code}It shows the code <b>{memoryDisk.account.code}</b>; say Yes there.{/if}
      This also turns on synced memory here.
    </p>
    <p class="muted small">Waiting…</p>
  {:else if step === "review" && preview}
    <h3>From {preview.name} to {place}</h3>
    <label class="check"><input type="checkbox" bind:checked={withSettings} /> Settings</label>
    {#if withSettings}
      <ul class="small muted">
        {#each preview.settings as k (k)}<li>{SETTING_LABELS[k] ?? k}</li>{/each}
      </ul>
    {/if}
    {#if preview.keys.length}
      <label class="check"
        ><input type="checkbox" bind:checked={withKeys} /> API keys too ({preview.keys.join(", ")})</label
      >
    {/if}
    {#if preview.missing.length}
      <p class="small">Missing here, installed one by one after you see each command:</p>
      {#each TOOL_ORDER.filter((t) => preview?.missing.includes(t)) as t (t)}
        <label class="check"><input type="checkbox" bind:checked={tools[t]} /> {TOOL_NAMES[t] ?? t}</label>
      {/each}
    {/if}
    {#if preview.localModels.length}
      <p class="small">Local models on {preview.name}:</p>
      {#each preview.localModels as m (m)}
        <label class="check">
          <input type="checkbox" bind:checked={models[m]} />
          {m}{#if sizeOf(m)}
            <span class="muted">({sizeOf(m)} GB)</span>{/if}
          {#if !fits(m)}<span class="warn">may not fit {place}'s memory</span>{/if}
        </label>
      {/each}
    {/if}
    <div class="row">
      <button type="button" class="btn primary" onclick={go}>Set it up</button>
      <button type="button" class="btn" onclick={no}>No, I'll set it up myself</button>
    </div>
  {:else if step === "work" || step === "done"}
    <h3>
      {step === "done" ? (left.length ? "Almost done" : `${place} is set up like ${preview?.name}`) : "Setting up…"}
    </h3>
    <ul class="small">
      {#each results as r (r)}<li>{r}</li>{/each}
    </ul>
    {#if installing}
      <p class="small">On {place}: <code>{installing.line}</code></p>
      <div class="term">
        <TerminalView
          projectId=""
          shell=""
          visible={true}
          start={(cols, rows, onEvent) => api.term.installStart(installing?.tool ?? "", cols, rows, onEvent)}
          endText="The install has ended."
          onexit={installEnded}
        />
      </div>
      {#if installing.ended}
        <button type="button" class="btn" onclick={afterInstall}>Go on</button>
      {:else}
        <p class="muted small">Installing… type in the terminal if it asks for something.</p>
      {/if}
    {/if}
    {#if step === "done"}
      {#if preview?.missing.includes("claude") && tools.claude !== false}
        <p class="small">Claude Code: install it and sign in here (only you can sign in).</p>
        <ClaudeCodeSetup compact />
      {/if}
      {#if left.length}
        <p class="small">Still to do:</p>
        <ul class="small">
          {#each left as l (l)}<li>{l}</li>{/each}
        </ul>
      {/if}
      <button type="button" class="btn primary" onclick={onclose}>Close</button>
    {/if}
  {/if}
  {#if busy}<p class="muted small">{busy}</p>{/if}
  {#if shownError(error)}<p class="error small">{shownError(error)}</p>{/if}
</section>

<style>
  .like {
    margin: var(--qx-space-3) 0;
    padding: var(--qx-space-2) var(--qx-space-3);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-card);
  }

  h3 {
    margin: 0 0 6px;
    font-size: 13px;
  }

  .muted {
    color: var(--qx-text-secondary);
  }

  .small {
    font-size: 12px;
  }

  .error {
    color: var(--qx-danger);
  }

  .warn {
    margin-left: 6px;
    color: var(--qx-warning);
    font-size: 11px;
  }

  .row {
    display: flex;
    gap: 8px;
    flex-wrap: wrap;
    margin-top: 8px;
  }

  .pick,
  .check {
    display: flex;
    gap: 6px;
    align-items: center;
    margin: 4px 0;
    font-size: 12px;
  }

  ul {
    margin: 4px 0 4px 18px;
    padding: 0;
  }

  .btn {
    padding: 4px 10px;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: var(--qx-bg-raised);
    color: inherit;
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

  .term {
    position: relative;
    height: 200px;
    margin: 6px 0;
    border-radius: 6px;
    background: #141416;
    overflow: hidden;
  }
</style>
