/**
 * Set up like my other device (O1-S), on the shown machine: the account's other devices' set-up copies, what one
 * would bring here, and copying it once. Offered after sign-in; No leaves the machine as a fresh install (the choice
 * stays in Settings > Account). The copy itself is sealed with the account's memory key, so a device without the key
 * gets it first (one Yes on a device that has it, as for synced memory).
 */
import { routed as invoke } from "$lib/remote";
import { errorText } from "$lib/api";
import { settings } from "./settings.svelte";

export interface SetupCopy {
  file: string;
  name: string;
  system: string;
  at: number;
}

/** A copy's device by name; one the account lists without a name (its sign-in is gone) by the copy's date and time (two copies are often made on the same day). */
export function copyLabel(c: Pick<SetupCopy, "name" | "at">): string {
  if (c.name) return c.name;
  if (c.at <= 0) return "A device";
  const day = new Date(c.at * 1000).toLocaleString(undefined, {
    day: "numeric",
    month: "short",
    year: "numeric",
    hour: "2-digit",
    minute: "2-digit",
  });
  return `A device (copy of ${day})`;
}

export interface SetupPreview {
  name: string;
  system: string;
  at: number;
  settings: string[];
  keys: string[];
  missing: string[];
  localModels: string[];
}

export interface SetupApplied {
  settings: number;
  keys: string[];
  keyProblems: string[];
}

/** Words for the settings that travel. */
export const SETTING_LABELS: Record<string, string> = {
  ai: "AI on or off",
  agent: "Which agent starts",
  compression: "Compression",
  agents: "Agent choices (model, mode, effort, tools)",
  monthlyBudgetUsd: "Monthly budget",
  memoryContext: "Memory in sessions",
  memoryBudget: "Memory size in sessions",
  brain: "Models and providers, in their order",
  team: "Team and decider",
  approveMinutes: "Approval minutes",
  appearance: "Appearance",
  updates: "Updates",
  languages: "Coding tools",
  chatHandover: "Chat handover",
  chatCleanupDays: "Chat clean-up",
  notifications: "Notifications",
  omniMuted: "Muted OmniRoute notes",
  tabsFollowProject: "Tabs follow the project",
};

export const TOOL_NAMES: Record<string, string> = {
  claude: "Claude Code",
  node: "Node.js",
  omniroute: "OmniRoute",
  ollama: "Ollama",
};

/** The order tools are installed in: Node before OmniRoute (it needs it). */
export const TOOL_ORDER = ["node", "claude", "omniroute", "ollama"];

/** Whether an error says the device lacks the account's memory key (it asks for it first). */
export const needsKey = (e: string) => e.includes("memory key");

class SetupLikeStore {
  copies = $state<SetupCopy[]>([]);
  error = $state("");
  /** Bumped on each switch: an answer from the machine before is dropped. */
  #shown = 0;

  /** The other devices' copies on the shown machine's account. Quiet when it is not signed in. */
  async load(): Promise<void> {
    const shown = ++this.#shown;
    try {
      const list = await invoke<SetupCopy[]>("setup_copies");
      if (shown === this.#shown) {
        this.copies = list;
        this.error = "";
        if (this.offered) this.held = true;
      }
    } catch (e) {
      if (shown !== this.#shown) return;
      this.copies = [];
      const t = errorText(e);
      this.error = t === "Not signed in." ? "" : t;
    }
  }

  /** The offer shows after sign-in until the machine answered it, when another device has a copy. */
  get offered(): boolean {
    return settings.value.setupOffer === "" && this.copies.length > 0;
  }

  /**
   * su1: the card is shown while offered and, once shown, until it is closed: copying answers the offer, which hid the
   * card before its summary of what was done and what is left.
   */
  held = $state(false);

  get card(): boolean {
    return this.held || this.offered;
  }

  /** The card was closed (or another machine or account is shown). */
  close(): void {
    this.held = false;
  }

  preview(file: string): Promise<SetupPreview> {
    return invoke<SetupPreview>("setup_preview", { file });
  }

  /** Copies the set-up once; the window then reads the machine's settings again. */
  async apply(file: string, withSettings: boolean, withKeys: boolean): Promise<SetupApplied> {
    this.held = true;
    await settings.flushed();
    const done = await invoke<SetupApplied>("setup_apply", { file, settings: withSettings, keys: withKeys });
    await settings.loadMachine();
    return done;
  }

  /** No: the machine stays as it is; the way back in stays in Settings > Account. */
  no(): void {
    settings.set("setupOffer", "no");
  }
}

export const setupLike = new SetupLikeStore();
