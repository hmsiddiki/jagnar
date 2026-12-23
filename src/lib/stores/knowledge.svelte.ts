/**
 * Jagnar's knowledge (O1-K): the shown machine's knowledge release. Each machine takes a newer release by itself with
 * the app update check (no Yes per file) and says in its Inbox what it learned; the window only shows it. Without a
 * release the lists shipped with Jagnar are used.
 */
import { routed as invoke } from "$lib/remote";
import { errorText } from "$lib/api";
import { strengthRelease, type StrengthRow } from "$lib/voiceStrength";
import {
  FREE_PROVIDERS,
  FREE_PROVIDERS_CHECKED_ON,
  LOCAL_MODELS,
  type FreeProvider,
  type LocalModel,
} from "$lib/agents/guides";
import {
  noteFor,
  releaseGuides,
  type KnowledgeRelease,
  type KnowledgeState,
  type ModelNote,
} from "$lib/agents/knowledge";
import { guides } from "./guides.svelte";
import { claudeModels } from "$lib/agents/claudeModelsState.svelte";
import { rolesRelease } from "$lib/agents/paidVoice";

/** What windows before O1-K kept themselves (a file kept after a Yes); the machine keeps it now. */
const OLD_KEYS = ["jagnar.knowledge.v1", "jagnar.knowledge.checked", "jagnar.knowledge.skipped"];

class KnowledgeStore {
  release = $state<KnowledgeRelease | null>(null);
  checkedAt = $state(0);
  checking = $state(false);
  error = $state("");
  #asks = 0;

  constructor() {
    try {
      if (typeof localStorage !== "undefined") for (const k of OLD_KEYS) localStorage.removeItem(k);
    } catch {
      // No storage: nothing to clear.
    }
  }

  #apply(st: KnowledgeState | null) {
    this.release = st?.release ?? null;
    this.checkedAt = st?.checkedAt ?? 0;
    this.error = st?.error ?? "";
    guides.release = releaseGuides(this.release);
    guides.catalogue = this.localModels;
    strengthRelease.rows = this.modelStrength;
    claudeModels.release = this.release?.parts.claudeModels?.items ?? [];
    rolesRelease.rows = (this.release?.parts.paidRoles?.items ?? []).filter(
      (r) => typeof r?.agent === "string" && typeof r.talker === "string" && typeof r.reviewer === "string",
    );
  }

  /** Reads the shown machine's release (a machine from before O1-K has none: the shipped lists are used). */
  async load(): Promise<void> {
    const ask = ++this.#asks;
    const st = await invoke<KnowledgeState>("knowledge_state").catch(() => null);
    if (ask === this.#asks) this.#apply(st);
  }

  /** Looks for a newer release on the shown machine now (it also looks by itself with the update check). */
  async check(): Promise<void> {
    const ask = ++this.#asks;
    this.checking = true;
    try {
      const st = await invoke<KnowledgeState>("knowledge_check");
      if (ask === this.#asks) this.#apply(st);
    } catch (e) {
      if (ask === this.#asks) this.error = errorText(e);
    } finally {
      this.checking = false;
    }
  }

  /** Another machine is shown: its release is read. */
  switched(): void {
    this.#apply(null);
    void this.load();
  }

  get freeProviders(): FreeProvider[] {
    return this.release?.parts.freeProviders?.items.length ? this.release.parts.freeProviders.items : FREE_PROVIDERS;
  }

  get freeProvidersCheckedOn(): string {
    const p = this.release?.parts.freeProviders;
    return p?.items.length ? (p.checkedOn ?? this.release!.published) : FREE_PROVIDERS_CHECKED_ON;
  }

  get localModels(): LocalModel[] {
    return this.release?.parts.localModels?.items.length ? this.release.parts.localModels.items : LOCAL_MODELS;
  }

  get modelNotes(): ModelNote[] {
    return this.release?.parts.modelNotes?.items ?? [];
  }

  /** PLAN-VOICE-HANDS 19: the release's model strength rows (they come before the built-in table). */
  get modelStrength(): StrengthRow[] {
    return this.release?.parts.modelStrength?.items ?? [];
  }

  /** The release's note on a model, or none (notes are shown, never change the user's order). */
  noteFor(id: string): ModelNote | undefined {
    return noteFor(this.modelNotes, id);
  }
}

export const knowledge = new KnowledgeStore();
