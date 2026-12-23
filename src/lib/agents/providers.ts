/**
 * Agents Jagnar can run. Each agent describes itself here: its models, permission modes, effort levels, settings and
 * configuration files. Jagnar's own interface reads these descriptions and names no agent itself, so later agents
 * (from extensions) plug in the same way.
 */
import type { Component } from "svelte";
import Hand from "@lucide/svelte/icons/hand";
import CodeXml from "@lucide/svelte/icons/code-xml";
import NotebookPen from "@lucide/svelte/icons/notebook-pen";
import Zap from "@lucide/svelte/icons/zap";
import { own } from "./ownModels.svelte";
import { claudeModels } from "./claudeModelsState.svelte";
import { BUILT_IN_CLAUDE, currentModels, familyOf, mergeRows, moreModels, today } from "./claudeModels";
import { voiceRolesOf, type VoiceRoles } from "./paidVoice";

export interface AgentModel {
  id: string;
  label: string;
  /** API price in US dollars per million tokens, [input, output], when known (for cost comparisons). */
  price?: [number, number];
  /** An earlier version shown under "More models" (not one of the agent's current models). */
  older?: true;
  /** Whether it is still served; a retiring one goes on `retires` (YYYY-MM-DD). */
  status?: "served" | "retiring" | "retired";
  retires?: string;
}

/** Models no longer offered and no longer in the Claude model table, so older sessions and plans still show their names. */
const RETIRED_LABELS: Record<string, string> = { "claude-fable-5-1": "Fable 5.1" };

export interface AgentMode {
  id: string;
  label: string;
  description: string;
  icon: Component;
}

export interface AgentProvider {
  id: string;
  name: string;
  /** Short words shown next to the name, for example "by its maker" or "command-line agent". */
  kind: string;
  /** Letter or symbol for the agent's badge. */
  badge: string;
  color: string;
  /** The current models, strongest first (what plans, routing and checks choose from). */
  models: AgentModel[];
  /** Earlier versions the pickers offer under "More models" (each marked `older`); none for most agents. */
  moreModels?: AgentModel[];
  defaultModel: string;
  modes: AgentMode[];
  defaultMode: string;
  /** Effort levels, lowest first; empty when the agent has none. */
  efforts: string[];
  defaultEffort: string;
  /** The agent can be pointed at another address (a proxy). */
  supportsBaseUrl: boolean;
  /** Text for the address setting. */
  baseUrlHint: string;
  /** Where to install it when it is not found. */
  installHint: string;
  /** A paid agent: its models cost per use, and the voice shows each as paid with its price (never as a free one). */
  paid?: boolean;
  /** Paid agents, for the voice: the cheapest fast model that talks and clicks, and the balanced strong one that
   * reviews a light talker's actions (paidVoice.ts; the knowledge release first, built-in rows second). */
  voiceRoles?: VoiceRoles;
}

export const CLAUDE_CODE: AgentProvider = {
  id: "claude-code",
  name: "Claude Code",
  kind: "Command-line coding agent",
  badge: "C",
  color: "#d97757",
  // Read from the installed Claude Code (claudeModels.ts), so a new model needs no Jagnar update; the built-in list
  // when it cannot be asked.
  get models() {
    return currentModels(claudeModels.current, mergeRows(claudeModels.release));
  },
  get moreModels() {
    const rows = mergeRows(claudeModels.release);
    return moreModels(currentModels(claudeModels.current, rows), rows, today());
  },
  /** The current Sonnet: strong enough for everyday work at a fifth of Opus's price. */
  get defaultModel() {
    return this.models.find((m) => familyOf(m.id) === "sonnet")?.id ?? "claude-sonnet-5-6";
  },
  modes: [
    {
      id: "default",
      label: "Manual",
      description: "Asks for your approval before each edit and command.",
      icon: Hand,
    },
    {
      id: "acceptEdits",
      label: "Edit automatically",
      description: "Edits files without asking; commands still ask.",
      icon: CodeXml,
    },
    {
      id: "plan",
      label: "Plan",
      description: "Explores the code and presents a plan; changes nothing.",
      icon: NotebookPen,
    },
    {
      id: "auto",
      label: "Auto",
      description: "Approves actions that pass a safety check and pauses for anything risky.",
      icon: Zap,
    },
  ],
  defaultMode: "default",
  efforts: ["low", "medium", "high", "xhigh", "max"],
  defaultEffort: "medium",
  supportsBaseUrl: true,
  baseUrlHint: "A proxy such as Headroom, for example http://127.0.0.1:8787. Empty: the agent's own setting.",
  installHint:
    "Not on the shown machine yet: Jagnar installs it below, or install it yourself so the claude command works in a terminal.",
  paid: true,
  get voiceRoles() {
    return voiceRolesOf(this.id, this.models);
  },
};

/** The paid agent the user has: any agent that is not Jagnar's own (Claude Code today, others as they come). */
export function paidAgent(): AgentProvider | undefined {
  return PROVIDERS.find((p) => p.id !== "jagnar");
}

/** Every paid agent Jagnar knows (Claude Code now; Codex, GitHub Copilot, Gemini CLI as they come), for the voice's
 * Paid section. The free talkers are not agents here and never in this list. */
export function paidAgents(): AgentProvider[] {
  return PROVIDERS.filter((p) => p.paid);
}

/** The model id that lets Jagnar's brain choose. */
export const AUTO_MODEL = "auto";

/**
 * Jagnar's own agent (Milestone 24): local models through Ollama and free or paid ones through OpenRouter, OmniRoute or
 * any OpenAI-compatible API, with Jagnar's brain choosing and falling back between them.
 */
export const JAGNAR_AGENT: AgentProvider = {
  id: "jagnar",
  name: "Jagnar agent",
  kind: "Local and free models, chosen by Jagnar",
  badge: "Q",
  color: "#0e9fb5",
  get models() {
    return [{ id: AUTO_MODEL, label: "Auto (Jagnar picks)" }, ...own.models];
  },
  defaultModel: AUTO_MODEL,
  modes: CLAUDE_CODE.modes.map((m) =>
    m.id === "auto"
      ? { ...m, description: "Edits and runs commands; asks first for risky ones (deleting, pushing, downloading)." }
      : m,
  ),
  defaultMode: "default",
  efforts: [],
  defaultEffort: "",
  supportsBaseUrl: false,
  baseUrlHint: "",
  installHint: "Add a model below: one on this computer through Ollama, or a free one through OpenRouter or OmniRoute.",
};

export const PROVIDERS: AgentProvider[] = [CLAUDE_CODE, JAGNAR_AGENT];

/** Agents planned for later, shown in the Agents panel so the user knows what is coming. */
export const COMING: { name: string; note: string }[] = [
  { name: "Codex CLI", note: "OpenAI's command-line agent" },
  { name: "Gemini CLI", note: "Google's command-line agent" },
  { name: "GitHub Copilot CLI", note: "GitHub's command-line agent" },
  { name: "Agents from extensions", note: "Added by Jagnar extensions" },
];

export function providerById(id: string | null | undefined): AgentProvider {
  return PROVIDERS.find((p) => p.id === id) ?? CLAUDE_CODE;
}

export function modelLabel(provider: AgentProvider, id: string): string {
  // A plan step that went to Jagnar's own agent with free models first (plan/runner.ts FREE_MODEL).
  if (id.startsWith("jagnar:")) return "Jagnar core (free)";
  // Free decides, paid works: a free model picks the paid agent's model for each message (24b).
  if (id === "auto" && provider.id !== "jagnar") return "Auto (a free model picks)";
  // Another agent's model (a plan run that used both): its own label.
  return (
    provider.models.find((m) => m.id === id)?.label ??
    PROVIDERS.flatMap((p) => [...p.models, ...(p.moreModels ?? [])]).find((m) => m.id === id)?.label ??
    mergeRows(claudeModels.release).find((r) => r.id === id)?.label ??
    BUILT_IN_CLAUDE.find((r) => r.id === id)?.label ??
    RETIRED_LABELS[id] ??
    id
  );
}
