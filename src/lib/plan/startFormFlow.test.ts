import { describe, expect, it } from "vitest";
import { formRound, samePlan, type PlanAt } from "./startFormFlow";
import type { StartForm } from "./startForm";

const formOf = (projectId: string) =>
  ({ status: "proposed", items: [], steps: [], note: projectId }) as unknown as StartForm;

describe("a start form round", () => {
  it("stays with the plan it began for when the owner opens another project while the agent answers", async () => {
    const view = { projectId: "b1", file: "PLAN.md" };
    const calls: string[] = [];
    const round = formRound(
      view,
      {
        prompt: async (at) => (calls.push(`prompt ${at.projectId}`), "read the plan"),
        ask: async (at) => {
          calls.push(`ask ${at.projectId}`);
          // The owner opens b2 while the plan agent is still answering.
          view.projectId = "b2";
          return "the agent's answer";
        },
        save: async (at) => (calls.push(`save ${at.projectId}`), formOf(at.projectId)),
      },
      () => view,
    );
    const { form, stillShown } = await round;
    expect(calls).toEqual(["prompt b1", "ask b1", "save b1"]);
    expect((form as unknown as { note: string }).note).toBe("b1");
    expect(stillShown).toBe(false);
  });

  it("shows the form when its plan is still in view", async () => {
    const view: PlanAt = { projectId: "b1", file: "PLAN.md" };
    const r = await formRound(
      view,
      { prompt: async () => "p", ask: async () => "a", save: async (at) => formOf(at.projectId) },
      () => view,
    );
    expect(r.stillShown).toBe(true);
  });

  it("tells plans apart by project and by file", () => {
    expect(samePlan({ projectId: "a", file: "PLAN.md" }, { projectId: "a", file: "PLAN.md" })).toBe(true);
    expect(samePlan({ projectId: "a", file: "PLAN.md" }, { projectId: "a", file: "TODO.md" })).toBe(false);
    expect(samePlan({ projectId: "a", file: "PLAN.md" }, { projectId: "b", file: "PLAN.md" })).toBe(false);
  });
});
