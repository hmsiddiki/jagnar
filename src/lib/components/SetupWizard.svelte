<script lang="ts">
  import { shownError } from "$lib/stores/linkState.svelte";
  /**
   * First-time setup (24c): one guided path so the user configures nothing by hand. It measures the computer and says
   * honestly what local models can do here, then sets up what the user ticks: a local model through Ollama (installed
   * if missing), OpenRouter (the user signs in and pastes the key; Qanuvi does the rest) and OmniRoute (installed,
   * started and connected; sign-ins open in the browser). Every install, page and sign-in waits for a click.
   * It is the shown machine's (24z3 D2): an install is asked first with its exact command, then runs in a terminal
   * on that machine, shown here (a password it asks for is typed there), and its end is said.
   */
  import { onMount } from "svelte";
  import { routed as invoke, shownMachine, shownPlace, shownPlaceTitle } from "$lib/remote";
  import { api } from "$lib/api";
  import { ask } from "$lib/stores/confirm.svelte";
  import TerminalView from "./TerminalView.svelte";
  import ClaudeCodeSetup from "./ClaudeCodeSetup.svelte";
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { errorText } from "$lib/api";
  import {
    localTicked,
    localVerdict,
    noneAnswered,
    oneYesQuestion,
    rankModels,
    recommend,
    score,
    type FoundModel,
  } from "$lib/agents/guides";
  import { noteLine } from "$lib/agents/knowledge";
  import { knowledge } from "$lib/stores/knowledge.svelte";
  import { brain } from "$lib/stores/brain.svelte";
  import { guides } from "$lib/stores/guides.svelte";
  import { omni } from "$lib/stores/omniroute.svelte";
  import { settings, type ModelProvider } from "$lib/stores/settings.svelte";
  import { wizard } from "$lib/stores/wizard.svelte";

  let { onclose }: { onclose: () => void } = $props();

  interface Tools {
    ollama: boolean;
    node: boolean;
    npm: boolean;
    omniroute: boolean;
    winget: boolean;
    os: string;
  }

  let tools = $state<Tools | null>(null);
  let room = $state<[number, number] | null>(null);
  // c1: Claude Code is suggested, never required (unticked).
  let want = $state({ local: false, openrouter: true, omniroute: true, claude: false });
  let step = $state<"pc" | "local" | "openrouter" | "omniroute" | "claude" | "done">("pc");
  let busy = $state("");
  let error = $state("");
  /** Where to get a tool by hand when there is no install command for it on the machine. */
  let link = $state<{ tool: string; url: string } | null>(null);
  /** The install running in the terminal below, and what it ended with. */
  let installing = $state<{ tool: string; line: string; ended: boolean } | null>(null);
  let outcome = $state("");
  const NAMES: Record<string, string> = { ollama: "Ollama", node: "Node.js", omniroute: "OmniRoute" };

  interface InstallPlan {
    tool: string;
    line: string;
    admin: boolean;
  }
  let orKey = $state("");
  /** O2-B: the paste box is only for those who choose it; OpenRouter's own sign-in is offered first. */
  let pasteKey = $state(false);

  const provider = (id: string) => settings.value.brain.providers.find((p) => p.id === id) as ModelProvider;
  let place = $state(shownPlace());
  let title = $state(shownPlaceTitle());
  let verdict = $derived(guides.machine ? localVerdict(guides.machine, title) : null);

  onMount(async () => {
    await guides.loadMachine();
    tools = await invoke<Tools>("setup_tools").catch(() => null);
    room = await invoke<[number, number] | null>("machine_room").catch(() => null);
    // o2a-3 (owner): local models start ticked only where they are good enough for coding; elsewhere the user ticks them.
    want.local = localTicked(verdict?.level, settings.value.brain.local, wizard.auto);
    if (wizard.auto) {
      wizard.auto = false;
      await setUpEverything();
    }
  });

  // ---------------------------------------------------------------- O2-A: everything with one yes

  /** What the one-yes run did, part by part (shown on the Done step). */
  let report = $state<{ part: string; ok: boolean; text: string }[]>([]);
  /** The one-yes run goes on (the step buttons wait). */
  let auto = $state(false);
  /** Resolves when the install shown in the terminal ends (the one-yes run waits for it). */
  let installDone: ((code: number | null) => void) | null = null;

  /** Installs a tool in the terminal below without asking again (the one yes covered it); true when it is there. */
  async function installNow(plan: InstallPlan): Promise<boolean> {
    outcome = "";
    installing = { tool: plan.tool, line: plan.line, ended: false };
    await new Promise<number | null>((resolve) => (installDone = resolve));
    const there = !!tools?.[plan.tool as keyof Tools];
    installing = null;
    return there;
  }

  /**
   * O2-A: one yes, then every ticked part by itself: installs (in the terminal below), models on this machine,
   * OpenRouter (its sign-in is the one browser step), OmniRoute; every model tried before use. A part that fails is
   * said on the Done step with its reason and the rest goes on.
   */
  async function setUpEverything() {
    if (!tools || !guides.machine) return;
    report = [];
    error = "";
    const needs: string[] = [];
    if (want.local && !tools.ollama) needs.push("ollama");
    if (want.omniroute && !tools.node) needs.push("node");
    if (want.omniroute && !tools.omniroute) needs.push("omniroute");
    const plans: Record<string, InstallPlan | string> = {};
    for (const t of needs)
      plans[t] = await invoke<InstallPlan>("setup_install_plan", { tool: t }).catch((e) => {
        const text = errorText(e);
        return text.startsWith("link:") ? `there is no install command here; get it from ${text.slice(5)}` : text;
      });
    // o2a-5: OmniRoute's command needs npm, which comes with the Node.js this same run installs first: it is shown as
    // npm's own line now and asked for again once Node.js is in (asked before, "npm was not found" stayed).
    const afterNode = new Set<string>();
    if (needs.includes("node") && typeof plans.node !== "string" && typeof plans.omniroute === "string") {
      plans.omniroute = { tool: "omniroute", line: "npm install -g omniroute", admin: false };
      afterNode.add("omniroute");
    }
    const gb = [guides.local?.coder?.model.sizeGb, guides.local?.chat?.model.sizeGb]
      .filter(Boolean)
      .reduce((a, b) => (a ?? 0) + (b ?? 0), 0);
    const installs = needs.filter((t) => typeof plans[t] !== "string");
    const question = oneYesQuestion({
      place,
      local: want.local,
      localGb: gb ?? 0,
      openrouter: want.openrouter,
      openrouterKept: !!brain.keys.openrouter,
      omniroute: want.omniroute,
      installs: installs.map((t) => ({ name: NAMES[t] ?? t, ...(plans[t] as InstallPlan) })),
    });
    if (!(await ask(question, { title: "Set up free AI", okLabel: "Set it up" }))) return;
    auto = true;
    const part = async (name: string, f: () => Promise<boolean>, done: string) => {
      error = "";
      let ok = false;
      try {
        ok = await f();
      } catch (e) {
        error = errorText(e);
      }
      report = [...report, { part: name, ok, text: ok ? done : error || "Not set up." }];
      error = "";
    };
    const tool = async (t: string): Promise<boolean> => {
      const p = afterNode.has(t) ? await invoke<InstallPlan>("setup_install_plan", { tool: t }) : plans[t];
      if (p === undefined) return true;
      if (typeof p === "string") throw new Error(`${NAMES[t] ?? t}: ${p}`);
      if (await installNow(p)) return true;
      throw new Error(outcome || `${NAMES[t] ?? t} was not installed.`);
    };
    try {
      if (want.local)
        await part(`Models on ${place}`, async () => (await tool("ollama")) && (await localModels()), "Ready.");
      if (want.openrouter)
        await part(
          "OpenRouter",
          async () => (brain.keys.openrouter || (await openRouterSignIn())) && (await openRouterModels()),
          "Free models that passed the test are in use.",
        );
      if (want.omniroute)
        await part(
          "OmniRoute",
          async () => (await tool("node")) && (await tool("omniroute")) && (await omniStart()) && (await omniModels()),
          "Running; its free models that passed the test are in use. Sign in with Google below for free Claude and Gemini.",
        );
    } finally {
      auto = false;
    }
    step = "done";
    finish();
  }

  const order = ["pc", "local", "openrouter", "omniroute", "claude", "done"] as const;
  function next() {
    // An earlier step's install result stays only while its terminal is still shown.
    if (!installing) outcome = "";
    const i = order.indexOf(step);
    for (const s of order.slice(i + 1)) {
      if (s === "done" || want[s as keyof typeof want]) {
        step = s;
        if (s === "done") finish();
        return;
      }
    }
  }

  async function run(label: string, f: () => Promise<unknown>) {
    busy = label;
    error = "";
    try {
      await f();
    } catch (e) {
      error = errorText(e);
    } finally {
      busy = "";
    }
  }

  async function install(tool: string) {
    error = "";
    link = null;
    outcome = "";
    const name = NAMES[tool] ?? tool;
    let plan: InstallPlan;
    try {
      plan = await invoke<InstallPlan>("setup_install_plan", { tool });
    } catch (e) {
      const text = errorText(e);
      if (text.startsWith("link:")) link = { tool, url: text.slice("link:".length) };
      else error = text;
      return;
    }
    const where = shownPlace();
    const lines = [`Install ${name} on ${where}? It runs:`, plan.line];
    if (plan.admin) lines.push(`Windows asks for permission on ${where}'s own screen: someone there has to click Yes.`);
    lines.push("You see it run here; if it asks for a password, type it in the terminal.");
    if (!(await ask(lines.join("\n\n"), { title: `Install ${name}`, okLabel: "Install" }))) return;
    installing = { tool, line: plan.line, ended: false };
  }

  /** The install ended: the tools are looked for again, and the wizard says whether it is there now. */
  async function installEnded(code: number | null) {
    const job = installing;
    if (!job) return;
    installing = { ...job, ended: true };
    tools = await invoke<Tools>("setup_tools").catch(() => tools);
    const name = NAMES[job.tool] ?? job.tool;
    const there = !!tools?.[job.tool as keyof Tools];
    outcome =
      there || code === 0
        ? `${name} is installed on ${place}.`
        : `${name} was not installed${code !== null ? ` (exit code ${code})` : ""}. What it said is above.`;
    if (code === 0 && !there)
      outcome += ` Qanuvi does not find it yet: restart Qanuvi on ${place} so it sees the new program.`;
    installDone?.(code);
    installDone = null;
  }

  /** The terminal goes and what the install ended with goes with it. */
  function closeInstall() {
    installing = null;
    outcome = "";
  }

  async function lookAgain() {
    link = null;
    tools = await invoke<Tools>("setup_tools").catch(() => tools);
  }

  // Local: get the suggested coder and chat models, then use them.
  async function getLocal() {
    if (await localModels()) next();
  }

  /** The suggested coder and chat models downloaded and in use; false with `error` set when not. */
  async function localModels(): Promise<boolean> {
    const p = provider("ollama");
    const s = guides.local;
    await run("Starting Ollama…", async () => {
      await brain.find(p);
      if (brain.errors[p.id]) throw new Error(brain.errors[p.id]);
    });
    if (error) return false;
    for (const m of [s?.coder, s?.chat]) {
      if (!m) continue;
      if (!brain.found[p.id]?.some((x) => x.name === m.model.name)) {
        busy = `Downloading ${m.model.name} (${m.model.sizeGb} GB)…`;
        const ok = await guides.pull(p, m.model.name);
        busy = "";
        if (!ok) {
          error = guides.pullError[m.model.name] ?? `${m.model.name} could not be downloaded.`;
          return false;
        }
        await brain.find(p);
      }
    }
    // O2-C: each is tried with a real call before it is used (a model that loads but cannot use tools is no agent).
    const failed: string[] = [];
    let used = 0;
    const names = [...new Set([s?.coder?.model.name, s?.chat?.model.name].filter(Boolean))];
    for (const name of names) {
      const found = brain.found[p.id]?.find((x) => x.name === name);
      if (!found) continue;
      busy = `Testing ${found.name} on ${place} (a short task; a model loading for the first time can take minutes)…`;
      const ok = await brain.probe(p, found);
      busy = "";
      if (ok) {
        brain.use(found);
        used++;
      } else {
        if (brain.uses(found.id)) brain.drop(found.id);
        failed.push(`${found.name}: ${brain.probes[found.id]?.text ?? "failed the test"}`);
      }
    }
    if (!used) {
      error = failed.length ? `The models on ${place} failed the test. ${failed.join(" · ")}` : "No model was set up.";
      return false;
    }
    settings.set("brain", { ...settings.value.brain, local: true });
    return true;
  }

  /**
   * O2-C: a provider's models tried with a real call, best first, until `keep` pass; at most `tries` are tried (free
   * daily limits are small). The ones that pass are used; one the list had that fails now is taken out (a model must
   * work in a real call to be kept). Answers their names; throws with the reasons when none passes.
   */
  async function testDown(p: ModelProvider, keep: number, tries: number): Promise<string[]> {
    const picks = recommend(brain.found[p.id] ?? [], {}, tries);
    if (!picks.length) throw new Error(`No free model that can use tools was found at ${p.id}.`);
    const ok: string[] = [];
    for (const c of picks) {
      if (ok.length >= keep) break;
      const m = c.model as Parameters<typeof brain.use>[0];
      if (await brain.probe(p, m)) {
        brain.use(m);
        ok.push(m.name);
      } else if (brain.uses(m.id)) brain.drop(m.id);
    }
    if (!ok.length) throw new Error(noneAnswered(picks.map((c) => brain.probes[c.model.id]?.text ?? "")));
    return ok;
  }

  // OpenRouter: the user pastes the key; Qanuvi keeps it, checks it, finds and tests the free models, uses the best.
  async function setUpOpenRouter() {
    const p = provider("openrouter");
    if (orKey.trim()) {
      const e = await brain.setKey(p.id, orKey.trim());
      if (e) return (error = e);
      orKey = "";
    }
    if (await openRouterModels()) next();
  }

  /** OpenRouter's key checked, its free models found and tested, the ones that answer in use. */
  async function openRouterModels(): Promise<boolean> {
    const p = provider("openrouter");
    await run("Checking the key and testing the free models (a short task each)…", async () => {
      await guides.checkKey(p);
      await brain.find(p);
      if (brain.errors[p.id]) throw new Error(brain.errors[p.id]);
      // w2 (Windows drive): when every test fails (OpenRouter's free daily limit used up) it is said, with the reason,
      // once (the wizard went on to "Done ... with 0 models").
      await testDown(p, 4, 8);
    });
    return !error;
  }

  /**
   * O2-B: OpenRouter's own sign-in hands the shown machine a key (nothing to make or paste): begun and finished on that
   * machine, the browser on this computer in between. Then the same check and tests as a pasted key.
   */
  async function signInOpenRouter() {
    if (await openRouterSignIn()) await setUpOpenRouter();
  }

  async function openRouterSignIn(): Promise<boolean> {
    await run("Waiting for OpenRouter in your browser…", async () => {
      const b = await invoke<{ url: string; state: string }>("openrouter_begin");
      const code = await invoke<string>("account_wait", { url: b.url, state: b.state, of: "openrouter" });
      await invoke("openrouter_finish", { state: b.state, code });
      brain.keys = { ...brain.keys, openrouter: true };
    });
    return !error;
  }

  // OmniRoute: installed, started and connected; OpenRouter's key reused; models tested; combo made.
  async function setUpOmniRoute() {
    await omniStart();
  }

  async function omniStart(): Promise<boolean> {
    const p = provider("omniroute");
    await run("Starting OmniRoute and connecting Qanuvi…", async () => {
      if (!brain.keys[p.id]) await brain.connect(p);
      else await brain.find(p);
      if (brain.errors[p.id] && !brain.keys[p.id]) throw new Error(brain.errors[p.id]);
      await omni.load(p);
      if (brain.keys.openrouter && !(omni.connections ?? []).some((c) => c.provider === "openrouter"))
        await omni.addKey(p, "openrouter", "", "openrouter");
    });
    return !error;
  }

  async function finishOmniRoute() {
    if (await omniModels()) next();
  }

  async function omniModels(): Promise<boolean> {
    const p = provider("omniroute");
    await run("Testing OmniRoute's models and making Qanuvi's combo…", async () => {
      await brain.find(p);
      // o2a-7: auto/best-chaos passed the old one-message test, then failed the first real question; now each model
      // does a short real task (a router twice) and only those that pass are used.
      const ok = (await testDown(p, 4, 10)).filter((n) => n.includes("/") && !n.startsWith("auto"));
      if (ok.length) await omni.makeCombo(p, "qanuvi-free", ok);
    });
    return !error;
  }

  /**
   * O2-C: the list ranked (online first for changes, the knowledge notes, quality, test speed; a question still goes
   * to a model on the machine first: the core does that). The Qanuvi agent is chosen only when a model passed the test.
   */
  function finish() {
    const b = settings.value.brain;
    const all = Object.values(brain.found).flat();
    const facts = (id: string) => {
      const found = all.find((x) => x.id === id) as FoundModel | undefined;
      const t = brain.probes[id];
      return {
        secs: t?.state === "ok" ? t.secs : undefined,
        tools: knowledge.noteFor(id)?.tools,
        score: found ? score(found)?.score : undefined,
      };
    };
    settings.set("brain", { ...b, models: rankModels(b.models, facts) });
    if (settings.value.brain.models.some((m) => brain.probes[m.id]?.state === "ok")) settings.set("agent", "qanuvi");
  }

  /** The list the agent tries, in order, with each model's test and note (the Done step). */
  let ranked = $derived(
    settings.value.brain.models.map((m) => ({
      id: m.id,
      local: !!m.local,
      test: brain.probes[m.id],
      note: noteLine(knowledge.noteFor(m.id)),
    })),
  );
  let passed = $derived(ranked.filter((r) => r.test?.state === "ok").length);
</script>

<div class="wizard">
  <div class="top">
    <strong>Set up free AI</strong>
    <span class="muted small">All of it after one yes, or step by step.</span>
    <span class="spacer"></span>
    <button type="button" class="link" onclick={onclose}>Close</button>
  </div>

  {#if step === "pc"}
    <h4>1. {title}</h4>
    {#if guides.machine}
      <p>
        {guides.machine.ramGb} GB memory{guides.machine.gpu
          ? `, ${guides.machine.gpu.name} (${guides.machine.gpu.vramGb} GB)`
          : ", no separate graphics card"}{room
          ? ` · free now: ${room[0].toFixed(1)} GB memory, ${room[1].toFixed(1)} GB on the card`
          : ""}.
      </p>
      {#if verdict}<p class="verdict {verdict.level}">{verdict.text}</p>{/if}
      <p class="muted small">Set up:</p>
      <label class="check"
        ><input type="checkbox" bind:checked={want.local} disabled={verdict?.level === "none"} /> A model on {place}
        (Ollama: free, works offline)</label
      >
      <label class="check"
        ><input type="checkbox" bind:checked={want.openrouter} /> OpenRouter (free online models; you sign in once in your
        browser, nothing to copy)</label
      >
      <label class="check"
        ><input type="checkbox" bind:checked={want.omniroute} /> OmniRoute (free Claude and Gemini through your Google account;
        Qanuvi installs and runs it)</label
      >
      <label class="check"
        ><input type="checkbox" bind:checked={want.claude} /> Claude Code (paid: a Claude subscription or an Anthropic
        Console account; Qanuvi installs it on {place} and you sign in from here)</label
      >
      <button type="button" class="btn primary" disabled={auto} onclick={setUpEverything}>Set it all up for me</button>
      <button type="button" class="btn" disabled={auto} onclick={next}>Step by step</button>
    {:else}
      <p class="muted">Looking at {place}…</p>
    {/if}
  {:else if step === "local"}
    <h4>2. A model on {place}</h4>
    {#if tools && !tools.ollama}
      <p>Ollama runs the models. It is not installed yet.</p>
      <button type="button" class="btn primary" disabled={!!busy || !!installing} onclick={() => install("ollama")}
        >Install Ollama</button
      >
    {:else}
      <p>
        Qanuvi downloads {[guides.local?.coder?.model.name, guides.local?.chat?.model.name]
          .filter(Boolean)
          .join(" and ")}
        ({[guides.local?.coder?.model.sizeGb, guides.local?.chat?.model.sizeGb]
          .filter(Boolean)
          .reduce((a, b) => (a ?? 0) + (b ?? 0), 0)} GB) and sets them up.
      </p>
      <button type="button" class="btn primary" disabled={!!busy} onclick={getLocal}>Get them</button>
    {/if}
    <button type="button" class="link" onclick={next}>Skip</button>
  {:else if step === "openrouter"}
    <h4>3. OpenRouter</h4>
    {#if brain.keys.openrouter}
      <p>A key is already kept. Qanuvi checks it and picks the best free models.</p>
    {:else if !pasteKey}
      <p>
        Sign in or sign up at OpenRouter (Google, GitHub or e-mail) in your browser; OpenRouter gives Qanuvi a key by
        itself, kept in your system's credential store. Qanuvi uses its free models only.
      </p>
      <button type="button" class="btn primary" disabled={!!busy} onclick={signInOpenRouter}
        >Sign in to OpenRouter</button
      >
      <button type="button" class="link" disabled={!!busy} onclick={() => (pasteKey = true)}>Paste a key instead</button
      >
    {:else}
      <ol class="small">
        <li>
          Sign in or sign up (Google, GitHub or e-mail):
          <button type="button" class="link" onclick={() => openUrl("https://openrouter.ai")}>open openrouter.ai</button
          >
        </li>
        <li>
          Make a key named Qanuvi and copy it:
          <button type="button" class="link" onclick={() => openUrl("https://openrouter.ai/keys")}
            >open the keys page</button
          >
        </li>
        <li>Paste it here; it goes to your system's credential store.</li>
      </ol>
      <input type="password" bind:value={orKey} placeholder="OpenRouter key" aria-label="OpenRouter key" />
    {/if}
    {#if brain.keys.openrouter || pasteKey}
      <button
        type="button"
        class="btn primary"
        disabled={!!busy || (!brain.keys.openrouter && !orKey.trim())}
        onclick={setUpOpenRouter}>Set it up</button
      >
    {/if}
    <button type="button" class="link" onclick={next}>Skip</button>
  {:else if step === "omniroute"}
    <h4>4. OmniRoute</h4>
    {#if tools && !tools.node}
      <p>OmniRoute needs Node.js.</p>
      <button type="button" class="btn primary" disabled={!!busy || !!installing} onclick={() => install("node")}
        >Install Node.js</button
      >
    {:else if tools && !tools.omniroute}
      <p>OmniRoute is not installed yet (MIT licence, from npm).</p>
      <button type="button" class="btn primary" disabled={!!busy || !!installing} onclick={() => install("omniroute")}
        >Install OmniRoute</button
      >
    {:else if !brain.keys.omniroute}
      <button type="button" class="btn primary" disabled={!!busy} onclick={setUpOmniRoute}>Start and connect it</button>
    {:else}
      <p>
        Connected. For the free Claude and Gemini models, sign in with your Google account (the page opens in your
        browser; come back when it says you are done).
      </p>
      <button
        type="button"
        class="btn"
        disabled={!!busy || !!omni.busy.antigravity}
        onclick={() => omni.signIn(provider("omniroute"), "antigravity")}
        >{omni.busy.antigravity ?? "Sign in with Google"}</button
      >
      <button type="button" class="btn primary" disabled={!!busy} onclick={finishOmniRoute}
        >Test the models and finish</button
      >
    {/if}
    <button type="button" class="link" onclick={next}>Skip</button>
  {:else if step === "claude"}
    <h4>5. Claude Code</h4>
    <ClaudeCodeSetup />
    <button type="button" class="btn primary" onclick={next}>Next</button>
  {:else}
    <h4>Done</h4>
    {#if report.length}
      <ul class="report small">
        {#each report as r (r.part)}
          <li class:bad={!r.ok}>{r.ok ? "✓" : "✗"} <strong>{r.part}</strong>: {r.text}</li>
        {/each}
      </ul>
      {#if report.some((r) => r.part === "OmniRoute" && r.ok)}
        <button
          type="button"
          class="btn"
          disabled={!!omni.busy.antigravity}
          onclick={() => omni.signIn(provider("omniroute"), "antigravity")}
          >{omni.busy.antigravity ?? "Sign in with Google"}</button
        >
      {/if}
      {#if report.some((r) => !r.ok)}
        <p class="muted small">What was not set up can be done step by step from the first page of this setup.</p>
      {/if}
    {/if}
    {#if passed}
      <p>
        The Qanuvi agent is set for new sessions. For a change it tries these in this order (online ones first; a
        question goes to a model on {place} first when there is one). You can reorder them any time.
      </p>
    {:else if ranked.length}
      <p class="error">
        No model passed the test now, so the agent was not changed. The models below were set up before and not tested
        here.
      </p>
    {:else}
      <p class="error">
        No free model works yet, so the Qanuvi agent is not ready. What failed is above; try again later, or set up
        another part step by step.
      </p>
    {/if}
    {#if ranked.length}
      <ol class="ranked small">
        {#each ranked as r (r.id)}
          <li class:bad={r.test?.state === "failed"}>
            <strong>{r.id}</strong>
            <span class="muted"
              >· {r.local ? `on ${place}` : "online"} · {r.test ? r.test.text : "not tested now"}{r.note
                ? ` · ${r.note}`
                : ""}</span
            >
          </li>
        {/each}
      </ol>
    {/if}
    <button type="button" class="btn primary" onclick={onclose}>Close</button>
  {/if}

  {#if busy}<p class="muted small">{busy}</p>{/if}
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
      <button type="button" class="link" onclick={closeInstall}>Close the terminal</button>
    {:else}
      <p class="muted small">Installing… type in the terminal if it asks for something.</p>
    {/if}
  {/if}
  {#if outcome}<p class="small">{outcome}</p>{/if}
  {#if link}
    <p class="small">
      There is no install command for {NAMES[link.tool] ?? link.tool} on {place}. Install it there from
      {#if shownMachine() === null}
        <button type="button" class="link" onclick={() => link && openUrl(link.url)}>{link.url}</button>,
      {:else}
        <code>{link.url}</code>,
      {/if}
      then <button type="button" class="link" onclick={lookAgain}>look again</button>.
    </p>
  {/if}
  {#if shownError(error)}<p class="error small">{shownError(error)}</p>{/if}
  <!-- w2: OmniRoute's own error only when it was chosen (it showed after OmniRoute was unticked). -->
  {#if want.omniroute && shownError(omni.error)}<p class="error small">{shownError(omni.error)}</p>{/if}
</div>

<style>
  .report {
    margin: 6px 0 10px;
    padding-left: 0;
    list-style: none;
    line-height: 1.6;
  }

  .ranked {
    margin: 4px 0 8px;
    padding-left: 18px;
    line-height: 1.6;
  }

  .ranked .bad {
    color: var(--qx-status-failed);
  }

  .report .bad {
    color: var(--qx-status-failed);
  }

  .wizard {
    margin: 8px 0;
    padding: 10px 12px;
    border: 1px solid var(--qx-accent);
    border-radius: 8px;
    background: var(--qx-bg-window);
    font-size: 12px;
  }

  .top {
    display: flex;
    align-items: center;
    gap: 8px;
  }

  h4 {
    margin: 10px 0 6px;
    font-size: 13px;
  }

  p {
    margin: 4px 0;
  }

  .verdict {
    padding: 6px 8px;
    border-left: 3px solid var(--qx-status-waiting);
    background: var(--qx-bg-panel);
  }

  .verdict.coding {
    border-color: var(--qx-status-done);
  }

  .verdict.none {
    border-color: var(--qx-status-failed);
  }

  .check {
    display: flex;
    gap: 6px;
    align-items: center;
    margin: 3px 0;
  }

  .muted {
    color: var(--qx-text-secondary);
  }

  .small {
    font-size: 11px;
  }

  .spacer {
    flex: 1;
  }

  .error {
    color: var(--qx-status-failed);
  }

  ol {
    margin: 4px 0;
    padding-left: 18px;
  }

  input[type="password"] {
    width: 260px;
    height: 24px;
    margin: 4px 8px 4px 0;
    padding: 0 6px;
    border: 1px solid var(--qx-border);
    border-radius: 4px;
    background: var(--qx-bg-panel);
    color: var(--qx-text);
    font: inherit;
  }

  .btn {
    height: 24px;
    margin: 6px 8px 0 0;
    padding: 0 10px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: var(--qx-bg-panel);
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
    opacity: 0.55;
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

  .term {
    position: relative;
    height: 200px;
    margin: 6px 0;
    border-radius: 6px;
    background: #141416;
    overflow: hidden;
  }

  code {
    padding: 1px 4px;
    border-radius: 4px;
    background: var(--qx-bg-panel);
    user-select: text;
  }
</style>
