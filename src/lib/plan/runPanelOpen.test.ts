import { describe, expect, it } from "vitest";
import { panelOpen, panelToggled } from "./runPanelOpen";

describe("the run panel is open only for the plan it was opened for", () => {
  it("one Run click on the next project's never-run plan opens its panel", () => {
    // Mac 2026-12-10: Run on b1, then b2 opened. The panel came up by itself for b2 (its start form imported b2's
    // plan), and the owner's Run click on b2 closed it; a second click opened it.
    let openFor = panelToggled(null, "b1", "PLAN.md");
    expect(panelOpen(openFor, "b1", "PLAN.md")).toBe(true);
    expect(panelOpen(openFor, "b2", "PLAN.md")).toBe(false);
    openFor = panelToggled(openFor, "b2", "PLAN.md");
    expect(panelOpen(openFor, "b2", "PLAN.md")).toBe(true);
  });

  it("another plan file of the same project starts closed", () => {
    const openFor = panelToggled(null, "p1", "PLAN.md");
    expect(panelOpen(openFor, "p1", "DEVELOPMENT-TASKLIST.md")).toBe(false);
  });

  it("no plan file (a project being opened) shows no panel", () => {
    const openFor = panelToggled(null, "p1", "PLAN.md");
    expect(panelOpen(openFor, "p1", "")).toBe(false);
  });

  it("Run again closes the panel of the plan in view", () => {
    const openFor = panelToggled(null, "p1", "PLAN.md");
    expect(panelToggled(openFor, "p1", "PLAN.md")).toBeNull();
  });
});
