// PLAN-VOICE-HANDS 8, the hand-off (owner 2026-12-18): the model that talks keeps simple jobs (talk, questions about
// the computer, opening things, short screen jobs with numbered controls) and gives real jobs to a worker. Decided by
// facts, never by the small model's confidence: the job needs code, a plan or files across folders, the user asked for
// the paid model, or a screen job got stuck (the same act failed twice, three looks without progress, too many steps).

import type { Talker, Worker } from "$lib/stores/voice.svelte";

/** Why a job went to the worker. */
export type HandOffWhy = "code" | "plan" | "files" | "paid" | "failed_twice" | "no_progress" | "long";

/** The reasons the talker may give for a job (the rest come from the screen loop). */
export const WORK_WHYS = ["code", "plan", "files", "paid"] as const;

/** Who does a handed-off job: the paid agent, or Jagnar's own agent on the free models. */
export type WorkerSeat = { kind: "paid" | "free"; agentId: string; name: string };

/** What This PC has for work: the paid agent (id, name) when installed, whether it is at its limit, free models set up. */
export type WorkHave = { paid?: { id: string; name: string }; paidLimited: boolean; free: boolean };

/** How long a usage limit is taken to last when its reset time is not known. */
export const LIMIT_HOURS = 1;

/** Whether the paid agent is still taken to be at its limit (one hit at `at`, ms; 0 = none). */
export function paidLimited(at: number, now = Date.now()): boolean {
  return at > 0 && now - at < LIMIT_HOURS * 3_600_000;
}

/**
 * Who gets the job (Settings, Voice, "Work goes to"), or why nobody can: Automatic = the paid agent when there is one
 * and its limit allows, else Jagnar's own agent on the free models; "same" = the voice's own side (the paid agent when
 * Claude Code talks, else the free models).
 */
export function workerSeat(worker: Worker, talker: Talker, have: WorkHave): WorkerSeat | { none: string } {
  const paid: WorkerSeat | null = have.paid ? { kind: "paid", agentId: have.paid.id, name: have.paid.name } : null;
  const free: WorkerSeat | null = have.free ? { kind: "free", agentId: "jagnar", name: "the free models" } : null;
  const usePaid = () =>
    !paid
      ? { none: "There is no paid agent on this computer." }
      : have.paidLimited
        ? { none: `${paid.name} is at its usage limit for now.` }
        : paid;
  const useFree = () => free ?? { none: "No free models are set up in Settings, Models." };
  if (worker === "paid") return usePaid();
  if (worker === "free") return useFree();
  if (worker === "same") return talker === "claude" ? usePaid() : useFree();
  if (paid && !have.paidLimited) return paid;
  if (free) return free;
  return paid ? usePaid() : { none: "There is no worker here: set up the paid agent or free models in Settings." };
}

/** Whether a screen job read by `reader` (Settings, Voice) is handed to the paid agent when it gets stuck. */
export function screenHandOff(reader: string, seat: WorkerSeat | { none: string }): boolean {
  // The automatic reader ("") is mostly Gemini Flash-Lite (PLAN-ASSISTANT 1): a stuck job goes to the paid agent.
  const readByPaid = reader.startsWith("claude:");
  return !readByPaid && "kind" in seat && seat.kind === "paid";
}

const WHY_WORDS: Record<HandOffWhy, string> = {
  code: "it needs code written or changed",
  plan: "it needs a plan",
  files: "it needs files across folders",
  paid: "the user asked for you",
  failed_twice: "on the screen, the same act failed twice",
  no_progress: "on the screen, three looks showed no progress",
  long: "on the screen, it took too many steps",
};

/** The job as the worker gets it: the whole job, why, a short summary of the talk, and the screen as text. */
export function workerBrief(a: {
  job: string;
  why: HandOffWhy;
  talk: { user: string; said: string }[];
  windows: { title: string; app: string }[];
  story?: string[];
}): string {
  const talk = a.talk
    .slice(-4)
    .map((t) => `User: ${t.user}\nVoice: ${t.said}`)
    .join("\n");
  const windows = a.windows
    .slice(0, 12)
    .map((w) => `- ${w.title} (${w.app})`)
    .join("\n");
  const story = (a.story ?? []).slice(-12).join("\n");
  return [
    `A job from Jagnar's voice (the user said it aloud): ${a.job}`,
    `It came to you because ${WHY_WORDS[a.why]}.`,
    talk && `The talk before it:\n${talk}`,
    story && `What was tried on the screen:\n${story}`,
    windows && `Open windows now, front first:\n${windows}`,
    "When you are done, start your reply with two or three plain spoken sentences saying what you did or found: they are read aloud. Details may follow.",
  ]
    .filter(Boolean)
    .join("\n\n");
}

/**
 * A job that starts inside a project (a plan for it) goes only to a worker allowed project details (Settings, Voice;
 * PLAN-VOICE-HANDS 25): a worker starting in the folder can read every file there, so leaving the folder and summary
 * out of the brief is not enough. The chosen seat when allowed, else the other seat when it is allowed and free to
 * work, else why nobody can.
 */
export function projectSeat(
  seat: WorkerSeat,
  allowed: readonly Talker[],
  have: WorkHave,
): WorkerSeat | { none: string } {
  const ok = (k: WorkerSeat["kind"]) => allowed.includes(k === "paid" ? "claude" : "free");
  if (ok(seat.kind)) return seat;
  if (seat.kind === "free" && ok("paid") && have.paid && !have.paidLimited)
    return { kind: "paid", agentId: have.paid.id, name: have.paid.name };
  if (seat.kind === "paid" && ok("free") && have.free)
    return { kind: "free", agentId: "jagnar", name: "the free models" };
  return {
    none: `${seat.name} is not allowed project details (Settings, Voice), and no allowed worker is free for it.`,
  };
}

/**
 * A stuck screen job taken over by the paid agent's screen reader: the same goal, and the steps already done carried
 * into the new job's story (voice_do "carry"), so it goes on from the screen as it was left instead of starting again
 * (Zorin voice log 2026-12-29: every stuck job was redone from the start).
 */
export function stuckTakeOver(
  goal: string,
  why: HandOffWhy,
  story: readonly string[] | undefined,
): { goal: string; carry?: { why: string; story: string[] } } {
  const done = (story ?? []).map((l) => l.trim()).filter(Boolean);
  return done.length ? { goal, carry: { why: WHY_WORDS[why], story: done } } : { goal };
}

/** The spoken line when a job is handed over. */
export function handOffSay(why: HandOffWhy, seat: WorkerSeat): string {
  const to = seat.kind === "paid" ? seat.name : "the free models";
  return why === "failed_twice" || why === "no_progress" || why === "long"
    ? `This is not going well on the screen, so I am handing it to ${to}.`
    : `I am handing this to ${to}; I will tell you when it is done.`;
}

/** The voice log line for a hand-off. */
export function sentLine(seat: WorkerSeat, why: HandOffWhy): string {
  return `sent to ${seat.name} (${why})`;
}

/** The job a talker named is too thin to hand over (a small model may put only "code" in it): the user's own words
 * go to the worker instead. */
export function jobToHand(job: string, heard: string): string {
  const words = job.trim().split(/\s+/).filter(Boolean);
  const thin = words.length < 3 || (WORK_WHYS as readonly string[]).includes(job.trim().toLowerCase());
  return thin && heard.trim() ? heard.trim() : job;
}
