/**
 * PLAN-LIVE-VIEW step 5: the Plan view of another machine, read through the relay without wasting it.
 * How often the open plan is looked at, where its list of plans comes from, and how the shown machine is reached.
 */
import { api } from "$lib/api";
import { NotOnMachine } from "$lib/remote";
import type { MasterStatus } from "$lib/stores/masters.svelte";

/** Soon after a change the plan is looked at every 4 s. */
export const POLL_MIN_MS = 4000;
/** While nothing changes the wait doubles up to 30 s. */
export const POLL_MAX_MS = 30_000;

/** The wait before the next look: short again after a change, 8 s at most while a run of the project works. */
export function nextPollWait(wait: number, changed: boolean, running: boolean): number {
  if (changed) return POLL_MIN_MS;
  return Math.min(wait * 2, running ? POLL_MIN_MS * 2 : POLL_MAX_MS);
}

/** The project's plans: the master finds them; an older master lists every Markdown file instead. */
export async function planFiles(projectId: string): Promise<string[]> {
  try {
    return await api.files.plans(projectId);
  } catch (e) {
    // An older master's "does not know the command" arrives as NotOnMachine.
    if (!(e instanceof NotOnMachine)) throw e;
    return api.files.markdown(projectId);
  }
}

/** How a paired machine on screen is reached now: "direct", "relay", or "" (not paired by relay, or not on). */
export function machineRoad(byRelay: boolean, status: MasterStatus): "" | "direct" | "relay" {
  if (!byRelay || status.state !== "on") return "";
  return status.direct ? "direct" : "relay";
}
