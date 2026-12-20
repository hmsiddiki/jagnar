import { describe, expect, it } from "vitest";
import { nextMonitorPlace, runGlance } from "./window.svelte";
import type { PlanRun } from "$lib/plan/runner";

describe("assistant window: next monitor", () => {
  const laptop = { x: 0, y: 0, w: 1440, h: 900 };
  const big = { x: 1440, y: -200, w: 2560, h: 1440 };

  it("stays put with one monitor", () => {
    expect(nextMonitorPlace([laptop], { x: 100, y: 100, w: 800, h: 600 })).toBeNull();
  });

  it("moves to the next monitor, keeping its place there", () => {
    expect(nextMonitorPlace([laptop, big], { x: 100, y: 50, w: 800, h: 600 })).toEqual({ x: 1540, y: -150 });
  });

  it("goes round from the last monitor to the first and keeps inside it", () => {
    expect(nextMonitorPlace([laptop, big], { x: 1440 + 2000, y: 600, w: 1000, h: 700 })).toEqual({ x: 440, y: 200 });
  });

  it("a window off every monitor goes to the second one", () => {
    expect(nextMonitorPlace([laptop, big], { x: -5000, y: -5000, w: 400, h: 300 })).toEqual({ x: 1440, y: -200 });
  });
});

describe("assistant window: plan run glance", () => {
  const step = (number: string, title: string, status: string) => ({ line: 1, number, title, attempts: [], status });
  it("says which plan, how far, and the step working now", () => {
    const run = {
      file: "docs/PLAN-ASSISTANT.md",
      status: "running",
      message: "",
      steps: [step("4", "Face", "done"), step("5", "Console tab", "running"), step("6", "Pop-out", "waiting")],
    } as unknown as PlanRun;
    expect(runGlance(run, true)).toEqual({
      running: true,
      file: "PLAN-ASSISTANT.md",
      status: "running",
      done: 1,
      total: 3,
      current: "5. Console tab",
      message: "",
    });
  });

  it("is empty without a run", () => {
    expect(runGlance(null, false)).toBeNull();
  });
});
