/**
 * O1 (f) login gates, as the window reads them (the core decides: src-tauri/src/gate.rs). A plain code editor works
 * without an account; the agent chat (whichever agent answers), plan runs, other machines, the voice assistant and tasks need this computer signed
 * in to a Jagnar account (free). A refusal comes as "Needs sign-in (agent): ..."; the window says it in plain words.
 */

export type GateFeature = "agent" | "plans" | "machines" | "voice" | "tasks";

const WHAT: Record<GateFeature, string> = {
  agent: "the agent chat",
  plans: "plan runs",
  machines: "other machines and servers",
  voice: "the voice assistant",
  tasks: "tasks and timers",
};

const RAW = /^Needs sign-in \((agent|plans|machines|voice|tasks)\)/;

/** The plain sentence for a refusal. */
export function gateText(f: GateFeature): string {
  return `Sign in to your Jagnar account to use ${WHAT[f]}. The account is free; the code editor works without it.`;
}

/** The feature a refusal names (in the core's words or already in plain words), or null for any other text. */
export function gateFeature(text: string | null | undefined): GateFeature | null {
  if (!text) return null;
  const raw = RAW.exec(text);
  if (raw) return raw[1] as GateFeature;
  for (const f of Object.keys(WHAT) as GateFeature[]) if (text === gateText(f)) return f;
  return null;
}

/** A refusal in plain words; any other text as it is. */
export function plainGate(text: string): string {
  const f = RAW.exec(text)?.[1] as GateFeature | undefined;
  return f ? gateText(f) : text;
}
