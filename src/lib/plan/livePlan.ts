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

/**
 * PLAN-MULTI-RELAY 5: the status line's road for the machine on screen: "direct", "via relay (Bangladesh)" (the
 * relay's place, when the master tells it), "via relay", or "" (not reached by relay, or not on).
 */
export function roadText(byRelay: boolean, status: MasterStatus): string {
  const road = machineRoad(byRelay, status);
  if (road !== "relay") return road;
  return status.relay ? `via relay (${status.relay})` : "via relay";
}

/** Whether a note of the folder watch is about the open plan file of this project (or too many changes to list). */
export function touchesPlan(
  last: { projectId: string; paths: string[]; all: boolean },
  projectId: string,
  file: string,
): boolean {
  if (last.projectId !== projectId) return false;
  const path = file.replaceAll("\\", "/");
  return last.all || last.paths.some((p) => p === path);
}

/** A "soon" look waits this long (several changes in a row are read once). */
export const SOON_MS = 300;

/**
 * Looks at a plan again and again: `look` says whether it changed. The wait follows `nextPollWait`; `soon()` looks
 * again shortly (a reported change, the window shown again) and, with a look in flight, right after it, so only one
 * chain of looks ever runs. Nothing is looked at while `hidden()`.
 */
export function planPoll(o: { look: () => Promise<boolean>; running: () => boolean; hidden: () => boolean }): {
  soon: () => void;
  stop: () => void;
} {
  let wait = POLL_MIN_MS;
  let timer: ReturnType<typeof setTimeout> | undefined;
  let stopped = false;
  let busy = false;
  let again = false;
  const at = (ms: number) => {
    clearTimeout(timer);
    timer = setTimeout(look, ms);
  };
  const look = async () => {
    busy = true;
    let changed = false;
    try {
      if (!o.hidden()) changed = await o.look();
    } catch {
      // A failed look counts as no change.
    }
    busy = false;
    if (stopped) return;
    if (again) {
      again = false;
      wait = POLL_MIN_MS;
      return at(SOON_MS);
    }
    wait = nextPollWait(wait, changed, o.running());
    at(wait);
  };
  const soon = () => {
    if (stopped || o.hidden()) return;
    if (busy) {
      again = true;
      return;
    }
    wait = POLL_MIN_MS;
    at(SOON_MS);
  };
  at(wait);
  return {
    soon,
    stop: () => {
      stopped = true;
      clearTimeout(timer);
    },
  };
}
