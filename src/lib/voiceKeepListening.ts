// Keep listening by itself (owner 2026-12-22). The voice switches keep listening on when the user calls it often (three
// wakes within five minutes) or when it runs a chat for them (words passed on to a chat or a worker), and off again
// after ten minutes with no talk. Keep listening the user switched on (by hand or by voice) is never timed out; only
// the user ends it. Pure: the clock is passed in, and the store applies what is decided here.

/** Who switched keep listening on: the user, the voice because it was called often, or the voice for a chat it runs.
 * "" = off, or switched on before this was kept (taken as the user's: never timed out). */
export type StayBy = "" | "user" | "often" | "job";

/** Wakes within OFTEN_MS that switch keep listening on by itself. */
export const OFTEN_WAKES = 3;
export const OFTEN_MS = 5 * 60_000;
/** Quiet that switches keep listening off again, when the voice switched it on. */
export const QUIET_MS = 10 * 60_000;
/** A chat handed over whose turn has not started by then is taken as never started: it no longer holds. */
export const START_MS = 2 * 60_000;

export const ON_LINE = "I'll keep listening.";
export const OFF_LINE = "I'll stop listening now.";

/** A switch the voice makes by itself: the settings to write, the line to say and the voice log line. */
export interface KeepSwitch {
  stay: boolean;
  by: StayBy;
  say: string;
  log: string;
}

export class KeepListening {
  #wakes: number[] = [];
  /** Chats run by the voice, oldest first: when each was started and whether its turn began. */
  #jobs: { at: number; began: boolean }[] = [];
  #lastTalk: number;

  constructor(private clock: () => number = Date.now) {
    // Started with keep listening on from an earlier time: the quiet counts from now.
    this.#lastTalk = clock();
  }

  /** Chats run by the voice that have not ended yet. */
  get jobs(): number {
    return this.#jobs.length;
  }

  /** "Hey Jagnar" was heard; `on` is whether keep listening is on now. */
  wake(on: boolean): KeepSwitch | null {
    const t = this.clock();
    this.#lastTalk = t;
    if (on) {
      this.#wakes = [];
      return null;
    }
    this.#wakes = [...this.#wakes.filter((w) => t - w < OFTEN_MS), t];
    if (this.#wakes.length < OFTEN_WAKES) return null;
    this.#wakes = [];
    return {
      stay: true,
      by: "often",
      say: ON_LINE,
      log: `called ${OFTEN_WAKES} times within ${OFTEN_MS / 60_000} minutes: keep listening switched on by itself`,
    };
  }

  /** A turn meant for the voice was heard (words not meant for it do not count). */
  talk(): void {
    this.#lastTalk = this.clock();
  }

  /** The voice started a chat for the user: keep listening stays on while it runs. `began`: already going (the
   * user dictating); otherwise the chat's turn must begin within START_MS (`jobBegan`) or the job is let go. */
  jobStart(on: boolean, began = false): KeepSwitch | null {
    const t = this.clock();
    this.#jobs.push({ at: t, began });
    this.#lastTalk = t;
    if (on) return null;
    this.#wakes = [];
    return {
      stay: true,
      by: "job",
      say: ON_LINE,
      log: "a chat run by voice: keep listening switched on by itself while it works",
    };
  }

  /** The turn of the oldest chat not begun yet began. */
  jobBegan(): void {
    const j = this.#jobs.find((x) => !x.began);
    if (j) j.began = true;
  }

  /** A chat the voice ran ended: from now on the quiet counts (keep listening stays until then). */
  jobEnd(): void {
    const i = this.#jobs.findIndex((x) => x.began);
    if (this.#jobs.length) this.#jobs.splice(i < 0 ? 0 : i, 1);
    this.#lastTalk = this.clock();
  }

  /** The user said stop or switched keep listening by hand: chats running no longer hold it, wakes count afresh. */
  userSwitched(): void {
    this.#jobs = [];
    this.#wakes = [];
    this.#lastTalk = this.clock();
  }

  /** Looked at now and then: keep listening the voice switched on ends after QUIET_MS with no talk and no chat running. */
  tick(on: boolean, by: StayBy): KeepSwitch | null {
    const t = this.clock();
    this.#jobs = this.#jobs.filter((j) => j.began || t - j.at < START_MS);
    if (!on || (by !== "often" && by !== "job") || this.#jobs.length > 0) return null;
    if (t - this.#lastTalk < QUIET_MS) return null;
    this.#wakes = [];
    return {
      stay: false,
      by: "",
      say: OFF_LINE,
      log: `${QUIET_MS / 60_000} minutes without talk: keep listening switched off by itself`,
    };
  }
}
