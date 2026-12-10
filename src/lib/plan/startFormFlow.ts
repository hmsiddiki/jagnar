/**
 * One round of the start form with the core and the plan agent, held to the plan it began for. The plan agent takes
 * a while to answer, and the owner may open another project or plan meanwhile; the window then shows that other
 * plan's form. Every call of the round goes to the plan it began for, and its result is shown only when that plan is
 * still the one in view (Mac 2026-12-10: b1's form, prepared while the owner opened b2, was saved as b2's form).
 */
import type { StartForm } from "./startForm";

/** A plan: its project and its file. */
export interface PlanAt {
  projectId: string;
  file: string;
}

export const samePlan = (a: PlanAt, b: PlanAt): boolean => a.projectId === b.projectId && a.file === b.file;

/** The calls of a round with the plan agent (`api.planRun` and `planner.ask` in the window; fakes in tests). */
export interface FormCalls {
  /** The prompt for the plan agent. */
  prompt(at: PlanAt): Promise<string>;
  /** The plan agent's answer to it. */
  ask(at: PlanAt, prompt: string): Promise<string>;
  /** The form after the core read the answer. */
  save(at: PlanAt, answer: string): Promise<StartForm>;
}

/**
 * Runs one round for the plan `at` (fixed when the round starts). Answers the form, and whether `at` is still the
 * plan `shown` gives at the end: only then does the window put the form on screen.
 */
export async function formRound(
  at: PlanAt,
  calls: FormCalls,
  shown: () => PlanAt,
): Promise<{ form: StartForm; stillShown: boolean }> {
  const fixed = { ...at };
  const prompt = await calls.prompt(fixed);
  const answer = await calls.ask(fixed, prompt);
  const form = await calls.save(fixed, answer);
  return { form, stillShown: samePlan(fixed, shown()) };
}
