/**
 * Jagnar's own agent (Milestone 24): finding models at the user's providers, keeping their keys (in the credential
 * store, through the app), choosing which models the brain may use, and what it has learned about them.
 */
import { deciderSeat } from "$lib/core/decider";
import { routed as invoke, shownPlace } from "$lib/remote";
import { api, errorText } from "$lib/api";
import { freeTier, settings, type ModelProvider, type OwnModel } from "./settings.svelte";

export interface ModelInfo {
  id: string;
  endpoint: string;
  name: string;
  local: boolean;
  free: boolean;
  tools: boolean;
  context: number;
  size: number;
}

/** Where a machine keeps model keys: its credential store, or (a server build) its environment. */
export type KeyStore = "store" | "environment";
/** One kept key of a provider as the window sees it: never the key, only its last 4 characters and the user's note. */
export type KeyRow = { slot: number; last4: string; note: string };
/** Google AI Studio: several keys may be kept; when one hits its limit the next answers (PLAN-ASSISTANT 2). */
export const MULTI_KEY_PROVIDERS = ["gemini"];

/** The variable a server reads a provider's key from (model_keys.rs env_name): JAGNAR_KEY_OPENROUTER. */
export function keyEnvName(providerId: string): string {
  return `JAGNAR_KEY_${providerId.toUpperCase().replace(/-/g, "_")}`;
}

/** A local provider's program on the shown machine (from local_server_status). */
export interface LocalServer {
  program: string;
  installed: boolean;
  path: string;
  start: string;
}

export interface ModelRecord {
  turns: number;
  finished: number;
  brokenCalls: number;
  calls: number;
  restUntil: number;
  lastProblem: string;
}

/** What Jagnar's agent gets for a session: the providers its models need (keys are added by the app) and the models. */
/**
 * A short decision from Jagnar core's free models, online ones first, one after another (24b/24e): the decider seat
 * when there is no paid agent, or while the paid one cannot answer. Returns the model that answered and its text;
 * throws when none did.
 */
export async function freeDecide(system: string, prompt: string): Promise<{ by: string; text: string }> {
  const setup = ownSetup();
  const seat = deciderSeat(
    null,
    setup.models.map((m) => ({ id: m.id, local: !!m.local })),
  );
  if (seat.kind !== "free") throw new Error("no free models are set up");
  // Google AI Studio's free models are asked before the other free ones (voice order, owner 2026-12-21).
  const ids = [
    ...seat.models.filter((id) => id.startsWith("gemini/")),
    ...seat.models.filter((id) => !id.startsWith("gemini/")),
  ];
  const ordered = { ...setup, models: ids.map((id) => setup.models.find((m) => m.id === id)!) };
  const [by, text] = await api.core.decide(JSON.stringify(ordered), system, prompt);
  return { by, text };
}

export function ownSetup() {
  const all = settings.value.brain;
  // Online only: models on this computer are left out, so Ollama is never asked, loaded or started.
  const b = all.local ? all : { ...all, models: all.models.filter((m) => !m.local && !m.id.startsWith("ollama/")) };
  return {
    endpoints: b.providers
      .filter((p) => b.models.some((m) => m.id.startsWith(`${p.id}/`)))
      .map(({ id, kind, url }) => ({ id, kind, url })),
    models: b.models.map(({ id, local, free, context }) => ({ id, local, free, context })),
  };
}

/** The setup to send with a session of this agent (only Jagnar's own agent needs one). */
export function setupFor(providerId: string) {
  return providerId === "jagnar" ? ownSetup() : null;
}

class BrainStore {
  found = $state<Record<string, ModelInfo[]>>({});
  errors = $state<Record<string, string>>({});
  searching = $state<Record<string, boolean>>({});
  keys = $state<Record<string, boolean>>({});
  /** PLAN-ASSISTANT 2: each provider's kept keys as the window sees them (last 4 characters and the account note). */
  keyList = $state<Record<string, KeyRow[]>>({});
  records = $state<Record<string, ModelRecord>>({});
  /** What Find is doing besides looking (starting a server), per provider. */
  notes = $state<Record<string, string>>({});
  /** Providers whose steps should be shown: the program is not installed here, or it needs its key. */
  missing = $state<Record<string, boolean>>({});
  /**
   * Models tried with a real call (O2-C: one small agent turn, a file read through a tool and answered), by model id:
   * whether they passed and how long it took. Kept while Jagnar runs.
   */
  probes = $state<Record<string, { state: "testing" | "ok" | "failed"; text: string; secs?: number }>>({});
  /** Where the shown machine keeps model keys. */
  keyStore = $state<KeyStore>("store");
  /** Why the shown machine could not say which keys it has (an older master), or "". */
  keyError = $state("");
  /** Counts machine switches, so a late answer from the machine before is dropped. */
  #gen = 0;
  /** Goes up each time another machine is shown (the Models page drops what was typed for the one before). */
  shownCount = $state(0);

  /** Whether each provider's key works, from one tiny real request (shown beside its key field). */
  keyChecks = $state<Record<string, { state: "checking" | "ok" | "failed"; text: string; at: number }>>({});

  /**
   * Checks `p`'s key with one tiny real request (with the first model the user chose from it, else the first it
   * lists). A check younger than 10 minutes is kept unless `force`.
   */
  async checkKey(p: ModelProvider, force = false): Promise<void> {
    const last = this.keyChecks[p.id];
    if (!force && last && (last.state === "checking" || Date.now() - last.at < 10 * 60_000)) return;
    const gen = this.#gen;
    this.keyChecks = { ...this.keyChecks, [p.id]: { state: "checking", text: "Checking the key…", at: Date.now() } };
    const chosen = settings.value.brain.models.find((m) => m.id.startsWith(`${p.id}/`));
    const model = chosen ? chosen.id.slice(p.id.length + 1) : null;
    let next: { state: "ok" | "failed"; text: string };
    try {
      const text = await invoke<string>("model_key_check", {
        endpoint: { id: p.id, kind: p.kind, url: p.url },
        ...(model ? { model } : {}),
      });
      next = { state: "ok", text };
    } catch (e) {
      next = { state: "failed", text: errorText(e).slice(0, 240) };
    }
    if (gen !== this.#gen) return;
    this.keyChecks = { ...this.keyChecks, [p.id]: { ...next, at: Date.now() } };
  }

  /** Tries a model with a real call (routers list models whose providers are not connected, or that fail real work). */
  async probe(p: ModelProvider, m: ModelInfo): Promise<boolean> {
    this.probes = { ...this.probes, [m.id]: { state: "testing", text: "testing…" } };
    const gen = this.#gen;
    try {
      const secs = await invoke<number>("model_probe", {
        endpoint: { id: p.id, kind: p.kind, url: p.url },
        model: m.name,
      });
      if (gen !== this.#gen) return false;
      this.probes = { ...this.probes, [m.id]: { state: "ok", text: `passed the test in ${secs.toFixed(1)} s`, secs } };
      return true;
    } catch (e) {
      if (gen !== this.#gen) return false;
      this.probes = {
        ...this.probes,
        [m.id]: { state: "failed", text: `failed the test: ${errorText(e).slice(0, 160)}` },
      };
      return false;
    }
  }

  async find(p: ModelProvider, all = false): Promise<void> {
    const endpoint = { id: p.id, kind: p.kind, url: p.url, paid: p.plan === "paid" };
    const list = () => invoke<ModelInfo[]>("models_list", { endpoint, all });
    const gen = this.#gen;
    const here = shownPlace();
    this.searching = { ...this.searching, [p.id]: true };
    this.errors = { ...this.errors, [p.id]: "" };
    this.notes = { ...this.notes, [p.id]: "" };
    this.missing = { ...this.missing, [p.id]: false };
    try {
      let models: ModelInfo[];
      try {
        models = await list();
      } catch (e) {
        // Nothing answers at a local address: look for the program on the shown machine, start it if it is installed,
        // otherwise show how to install it.
        const server = /could not be reached/.test(errorText(e))
          ? await invoke<LocalServer | null>("local_server_status", { endpoint, start: p.start ?? null }).catch(
              () => null,
            )
          : null;
        if (!server || gen !== this.#gen) throw e;
        const name = server.program === "ollama" ? "Ollama" : server.program === "omniroute" ? "OmniRoute" : p.name;
        if (!server.installed) {
          this.missing = { ...this.missing, [p.id]: true };
          throw new Error(`${name} is not installed on ${here}. The steps below install it.`);
        }
        this.notes = {
          ...this.notes,
          [p.id]: `${name} is installed (${server.path}) but was not running. Starting it: ${server.start}`,
        };
        await invoke("local_server_start", { endpoint, start: p.start ?? null });
        this.notes = { ...this.notes, [p.id]: `Started ${name}.` };
        models = await list();
      }
      if (gen !== this.#gen) return;
      this.found = { ...this.found, [p.id]: models };
      if (!models.length)
        this.errors = {
          ...this.errors,
          [p.id]:
            p.kind === "ollama"
              ? "No models yet. Get one with: ollama pull qwen2.5-coder:7b"
              : p.id === "omniroute"
                ? "No models yet: OmniRoute has no providers connected. Open its dashboard (step by step below) and connect the free ones."
                : "No models found.",
        };
    } catch (e) {
      if (gen !== this.#gen) return;
      let text = errorText(e);
      // Running, but it wants a key: say so and show the steps (they say where the key is).
      if (/\b401\b|authentication required|invalid_api_key|unauthori[sz]ed/i.test(text)) {
        text = this.keys[p.id]
          ? `${p.name} refused the key kept for it. Copy a new one from ${p.name} and save it above.`
          : p.id === "omniroute"
            ? `${p.name} is running and needs its key. Press Connect Jagnar (OmniRoute makes one for Jagnar), or copy one as the steps below say.`
            : `${p.name} is running and needs its key. The steps below say where to copy it; paste it above and press Save key.`;
        this.missing = { ...this.missing, [p.id]: true };
      }
      this.errors = { ...this.errors, [p.id]: text };
    } finally {
      if (gen === this.#gen) this.searching = { ...this.searching, [p.id]: false };
    }
  }

  /** OmniRoute on the shown machine: it makes a key named Jagnar, kept in that machine's credential store; then its models are found. */
  async connect(p: ModelProvider): Promise<void> {
    this.searching = { ...this.searching, [p.id]: true };
    this.errors = { ...this.errors, [p.id]: "" };
    this.notes = { ...this.notes, [p.id]: "Asking OmniRoute for a key named Jagnar…" };
    try {
      await invoke("omniroute_connect", { endpoint: { id: p.id, kind: p.kind, url: p.url } });
      this.keys = { ...this.keys, [p.id]: true };
      this.notes = {
        ...this.notes,
        [p.id]: `Connected: OmniRoute made a key named Jagnar, kept in ${shownPlace() === "this computer" ? "your system" : shownPlace()}'s credential store.`,
      };
      this.missing = { ...this.missing, [p.id]: false };
    } catch (e) {
      this.notes = { ...this.notes, [p.id]: "" };
      this.errors = { ...this.errors, [p.id]: errorText(e) };
      return;
    } finally {
      this.searching = { ...this.searching, [p.id]: false };
    }
    const note = this.notes[p.id];
    await this.find(p);
    if (!this.errors[p.id]) this.notes = { ...this.notes, [p.id]: note };
  }

  /** OmniRoute's server on the shown machine: running or not (null while unknown), and the switch's work. */
  server = $state<Record<string, boolean | null>>({});
  serverBusy = $state<Record<string, boolean>>({});

  async serverState(p: ModelProvider): Promise<void> {
    const gen = this.#gen;
    const on = await invoke<boolean>("local_server_running", {
      endpoint: { id: p.id, kind: p.kind, url: p.url },
    }).catch(() => null);
    if (gen === this.#gen) this.server = { ...this.server, [p.id]: on };
  }

  /** Owner 2026-12-02: OmniRoute's server gets a visible on/off switch (a Groq key failed while it was off). */
  async switchServer(p: ModelProvider, on: boolean): Promise<void> {
    const endpoint = { id: p.id, kind: p.kind, url: p.url };
    this.serverBusy = { ...this.serverBusy, [p.id]: true };
    this.errors = { ...this.errors, [p.id]: "" };
    try {
      await invoke(on ? "local_server_start" : "local_server_stop", { endpoint, start: p.start ?? null });
      this.notes = { ...this.notes, [p.id]: on ? "OmniRoute is running." : "OmniRoute is stopped." };
    } catch (e) {
      this.errors = { ...this.errors, [p.id]: errorText(e) };
    } finally {
      this.serverBusy = { ...this.serverBusy, [p.id]: false };
      await this.serverState(p);
    }
  }

  /** Which keys the shown machine has; an older master that cannot say leaves none and sets keyError. */
  async loadKeys(): Promise<void> {
    const gen = this.#gen;
    try {
      const store = await invoke<KeyStore>("model_key_store");
      const keys: Record<string, boolean> = {};
      for (const p of settings.value.brain.providers) {
        if (p.kind === "ollama") continue;
        keys[p.id] = await invoke<boolean>("model_key_has", { endpoint: p.id });
      }
      const lists: Record<string, KeyRow[]> = {};
      for (const id of Object.keys(keys).filter((k) => keys[k])) {
        // An older master cannot list them: the row then shows "Key kept" as before.
        lists[id] = await invoke<KeyRow[]>("model_keys_list", { endpoint: id }).catch(() => []);
      }
      if (gen !== this.#gen) return;
      this.keyStore = store;
      this.keys = keys;
      this.keyList = lists;
      this.keyError = "";
    } catch (e) {
      if (gen !== this.#gen) return;
      this.keys = {};
      this.keyError = errorText(e);
    }
  }

  async setKey(providerId: string, key: string, slot: number | "new" = 1, note?: string): Promise<string> {
    try {
      await invoke("model_key_set", { endpoint: providerId, key, slot, ...(note === undefined ? {} : { note }) });
      await this.#reloadKeys(providerId);
      return "";
    } catch (e) {
      return errorText(e);
    }
  }

  /** Keeps (or with empty text forgets) the account note of one key ("work Gmail"). */
  async setKeyNote(providerId: string, slot: number, note: string): Promise<string> {
    try {
      await invoke("model_key_note", { endpoint: providerId, slot, note });
      await this.#reloadKeys(providerId);
      return "";
    } catch (e) {
      return errorText(e);
    }
  }

  async #reloadKeys(providerId: string): Promise<void> {
    const list = await invoke<KeyRow[]>("model_keys_list", { endpoint: providerId }).catch(() => null);
    const has = list ? list.length > 0 : await invoke<boolean>("model_key_has", { endpoint: providerId });
    this.keys = { ...this.keys, [providerId]: has };
    this.keyList = { ...this.keyList, [providerId]: list ?? [] };
  }

  async loadRecords(): Promise<void> {
    const gen = this.#gen;
    const r = await invoke<{ models: Record<string, ModelRecord> } | null>("brain_records").catch(() => ({
      models: {},
    }));
    if (gen === this.#gen) this.records = r?.models ?? {};
  }

  /**
   * Another machine is on screen (24z3 D1): what was found, tried and kept belongs to the one before, so it is
   * dropped and the new machine's keys and records are read. Answers still coming from the one before are ignored.
   */
  async switched(): Promise<void> {
    this.#gen++;
    this.shownCount++;
    this.found = {};
    this.server = {};
    this.errors = {};
    this.searching = {};
    this.notes = {};
    this.missing = {};
    this.probes = {};
    this.keyChecks = {};
    this.keys = {};
    this.keyList = {};
    this.records = {};
    this.keyStore = "store";
    this.keyError = "";
    await Promise.all([this.loadKeys(), this.loadRecords()]);
  }

  uses(id: string): boolean {
    return settings.value.brain.models.some((m) => m.id === id);
  }

  use(m: ModelInfo): void {
    if (this.uses(m.id)) return;
    const next: OwnModel = { id: m.id, label: m.name, local: m.local, free: m.free, context: m.context };
    const b = settings.value.brain;
    settings.set("brain", { ...b, models: [...b.models, next] });
  }

  drop(id: string): void {
    const b = settings.value.brain;
    settings.set("brain", { ...b, models: b.models.filter((m) => m.id !== id) });
  }

  /** Empties the brain's list (the models stay where they are; they can be added again). */
  clear(): void {
    settings.set("brain", { ...settings.value.brain, models: [] });
  }

  /** Moves a model up (-1) or down (+1) in the user's order. */
  move(id: string, by: -1 | 1): void {
    const b = settings.value.brain;
    const list = [...b.models];
    const i = list.findIndex((m) => m.id === id);
    const j = i + by;
    if (i < 0 || j < 0 || j >= list.length) return;
    [list[i], list[j]] = [list[j], list[i]];
    settings.set("brain", { ...b, models: list });
  }

  saveProvider(p: ModelProvider): void {
    const b = settings.value.brain;
    const providers = b.providers.some((x) => x.id === p.id)
      ? b.providers.map((x) => (x.id === p.id ? p : x))
      : [...b.providers, p];
    settings.set("brain", { ...b, providers });
  }

  /**
   * Owner 2026-12-03: a key on a paid plan makes the free-tier models cost money, so none of that provider's models
   * counts as free ("free models only" runs leave them alone); back on the free tier, its free-tier ones count again.
   */
  setPlan(p: ModelProvider, paid: boolean): void {
    const b = settings.value.brain;
    const { plan: _old, ...rest } = p;
    const next: ModelProvider = paid ? { ...rest, plan: "paid" } : rest;
    const providers = b.providers.map((x) => (x.id === p.id ? next : x));
    const models = b.models.map((m) =>
      m.id.startsWith(`${p.id}/`) && !m.local
        ? { ...m, free: !paid && freeTier(p.url, m.id.slice(p.id.length + 1)) }
        : m,
    );
    settings.set("brain", { ...b, providers, models });
    // What was found under the old plan is listed again under the new one.
    this.found = {
      ...this.found,
      [p.id]: (this.found[p.id] ?? []).map((f) => ({ ...f, free: !paid && freeTier(p.url, f.name) })),
    };
  }
}

export const brain = new BrainStore();
