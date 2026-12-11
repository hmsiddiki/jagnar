import { describe, expect, it } from "vitest";
import {
  addOrderNeeds,
  addStepNeeds,
  findTaskLists,
  hasNoSteps,
  isFollowUpsOnly,
  pickDefaultPlan,
  nextStatus,
  parsePlan,
  setStepModel,
  setStepStatus,
  setStepTitle,
} from "./tasklist";

const SAMPLE = [
  "# Work map",
  "",
  "## Stage 1",
  "",
  "- [x] **1. Project setup and an empty window**",
  "  - Done on Windows.",
  "    More detail.",
  "",
  "- [-] **2. Layout: sidebar and panes** (built 2026-11-10, waiting for the owner's",
  "  review)",
  "  - Three panes.",
  "  - Model: claude-opus-5-5",
  "",
  "- [ ] **1b. Updates** (moved later)",
  "",
  "## Stage 2",
  "",
  "- [!] Plain step without bold",
  "- [ ] **15b. Git like VS Code** (added by the owner)",
  "  - Decorations.",
  "",
  "Some paragraph.",
].join("\n");

describe("parsePlan", () => {
  const plan = parsePlan(SAMPLE);

  it("finds sections and steps with their status, number, title and note", () => {
    expect(plan.steps.map((s) => [s.status, s.number, s.title])).toEqual([
      ["x", "1", "Project setup and an empty window"],
      ["-", "2", "Layout: sidebar and panes"],
      [" ", "1b", "Updates"],
      ["!", null, "Plain step without bold"],
      [" ", "15b", "Git like VS Code"],
    ]);
    expect(plan.sections.map((s) => [s.title, s.steps.length])).toEqual([
      ["Work map", 0],
      ["Stage 1", 3],
      ["Stage 2", 2],
    ]);
  });

  it("joins a note that continues on the next line", () => {
    expect(plan.steps[1].note).toBe("(built 2026-11-10, waiting for the owner's review)");
  });

  it("keeps details and reads the model line", () => {
    expect(plan.steps[0].details).toEqual(["- Done on Windows.", "  More detail."]);
    expect(plan.steps[1].details).toEqual(["- Three panes."]);
    expect(plan.steps[1].model).toBe("claude-opus-5-5");
    expect(plan.steps[0].model).toBeNull();
  });

  it("ends a step at an unindented paragraph", () => {
    expect(plan.steps[4].details).toEqual(["- Decorations."]);
  });

  it("parses a Windows file with CRLF line endings", () => {
    const crlf = parsePlan(SAMPLE.replace(/\n/g, "\r\n"));
    expect(crlf.eol).toBe("\r\n");
    expect(crlf.steps).toHaveLength(5);
  });
});

describe("editing", () => {
  it("changes only the status character of one line", () => {
    const out = setStepStatus(SAMPLE, 13, "x");
    expect(out.split("\n")[13]).toBe("- [x] **1b. Updates** (moved later)");
    const changed = out.split("\n").filter((l, i) => l !== SAMPLE.split("\n")[i]);
    expect(changed).toHaveLength(1);
  });

  it("keeps CRLF line endings", () => {
    const crlf = SAMPLE.replace(/\n/g, "\r\n");
    const out = setStepStatus(crlf, 4, " ");
    expect(out).toBe(crlf.replace("- [x] **1. Project", "- [ ] **1. Project"));
  });

  it("refuses to edit when the file no longer matches what was shown", () => {
    expect(() => setStepStatus(SAMPLE, 5, "x")).toThrow(/changed/);
    expect(() => setStepStatus(SAMPLE, 4, "x", "Another title")).toThrow(/changed/);
  });

  it("renames a step and keeps its number and note", () => {
    const out = setStepTitle(SAMPLE, 13, "Updates and **channels**");
    expect(out.split("\n")[13]).toBe("- [ ] **1b. Updates and channels** (moved later)");
    expect(setStepTitle(SAMPLE, 17, "Plain renamed").split("\n")[17]).toBe("- [!] Plain renamed");
    expect(() => setStepTitle(SAMPLE, 13, "  ")).toThrow();
  });

  it("reads the number of a step written without bold, and keeps it on rename", () => {
    const text = "# P\n\n- [ ] 1a. Add `slugify` to util.js\n- [x] 12-2. Docs\n- [ ] Plain step";
    expect(parsePlan(text).steps.map((s) => [s.number, s.title])).toEqual([
      ["1a", "Add `slugify` to util.js"],
      ["12-2", "Docs"],
      [null, "Plain step"],
    ]);
    expect(setStepTitle(text, 2, "Add slugify").split("\n")[2]).toBe("- [ ] 1a. Add slugify");
  });

  it("adds, changes and removes the model line", () => {
    const added = setStepModel(SAMPLE, 13, "claude-haiku-5-5");
    expect(added.split("\n").slice(13, 15)).toEqual([
      "- [ ] **1b. Updates** (moved later)",
      "  - Model: claude-haiku-5-5",
    ]);
    expect(parsePlan(added).steps[2].model).toBe("claude-haiku-5-5");

    // A step with a continued note gets the model line after the continuation.
    const second = setStepModel(SAMPLE, 4, "claude-sonnet-5-5");
    expect(second.split("\n")[5]).toBe("  - Model: claude-sonnet-5-5");

    const changed = setStepModel(SAMPLE, 8, "claude-fable-5-2");
    expect(changed.split("\n")[11]).toBe("  - Model: claude-fable-5-2");
    const removed = setStepModel(SAMPLE, 8, null);
    expect(removed.split("\n")).toHaveLength(SAMPLE.split("\n").length - 1);
    expect(parsePlan(removed).steps[1].model).toBeNull();
    expect(() => setStepModel(SAMPLE, 8, "two words")).toThrow();
  });

  it("cycles through the statuses", () => {
    expect(nextStatus(" ")).toBe("-");
    expect(nextStatus("-")).toBe("x");
    expect(nextStatus("x")).toBe("!");
    expect(nextStatus("!")).toBe(" ");
  });
});

describe("findTaskLists", () => {
  it("finds likely task lists, top-level first", () => {
    expect(
      findTaskLists([
        "docs/ROADMAP.md",
        "README.md",
        "DEVELOPMENT-TASKLIST.md",
        "node_modules/x/TODO.md",
        "notes/todo-list.md",
        "QLOPY-CORE-UPGRADE-PLAN.md",
        "content/plugins/shop/PLAN-D.md",
        "uploads/updates/backups/2026/content/plugins/shop/DEVELOPMENT-TASKLIST.md",
        "vendor/lib/TODO.md",
      ]),
    ).toEqual([
      "DEVELOPMENT-TASKLIST.md",
      "QLOPY-CORE-UPGRADE-PLAN.md",
      "docs/ROADMAP.md",
      "notes/todo-list.md",
      "content/plugins/shop/PLAN-D.md",
    ]);
  });
});

describe("order from the check before a run (R2e g)", () => {
  const text = [
    "## Steps",
    "- [ ] **1. First**",
    "  - do it",
    "- [ ] **2. Second**",
    "  - Needs: 1",
    "- [ ] **3. Third**",
    "",
  ].join("\n");
  it("writes a Needs line or adds to the one there", () => {
    const first = addStepNeeds(text, 1, ["3"]);
    expect(first).toContain("- [ ] **1. First**\n  - do it\n  - Needs: 3\n- [ ] **2. Second**");
    expect(parsePlan(first).steps[0].needs).toEqual(["3"]);
    const second = addStepNeeds(text, 3, ["3", "1"]);
    expect(second).toContain("  - Needs: 1, 3\n- [ ] **3. Third**");
    expect(addStepNeeds(text, 3, ["1"])).toBe(text);
    expect(addStepNeeds(text.replace(/\n/g, "\r\n"), 1, ["2"])).toContain("  - Needs: 2\r\n");
  });
  it("writes order decisions for steps in the plan, never in a circle", () => {
    const r = addOrderNeeds(text, [
      { step: "1", after: ["3", "9"] },
      { step: "3", after: ["1"] }, // 1 now waits for 3: a circle
      { step: "2", after: ["3"] },
      { step: "7", after: ["1"] },
    ]);
    expect(r.added).toEqual([
      { step: "1", after: ["3"] },
      { step: "2", after: ["3"] },
    ]);
    const steps = parsePlan(r.text).steps;
    expect(steps.map((s) => s.needs)).toEqual([["3"], ["1", "3"], []]);
    expect(addOrderNeeds(text, []).text).toBe(text);
  });
});

describe("needs and skipped lines (24f)", () => {
  const text = [
    "## Steps",
    "- [ ] **1. First**",
    "- [ ] **2. Second**",
    "  - do it",
    "  - Needs: 1, docs/OTHER.md#4",
    "- [ ] **3. Third**",
    "",
  ].join("\n");

  it("reads what a step needs", () => {
    const steps = parsePlan(text).steps;
    expect(steps[1].needs).toEqual(["1", "docs/OTHER.md#4"]);
    expect(steps[0].needs).toEqual([]);
  });
});

describe("default plan file and retro follow-ups", () => {
  const rf = [
    "# Development tasklist",
    "",
    "## Follow-up from the retro",
    "- [ ] **RF-d0e003e98a36** (plan PLAN.md, run abc): check the export",
  ].join("\n");

  it("knows a file of retro follow-ups only", () => {
    expect(isFollowUpsOnly(rf)).toBe(true);
    expect(isFollowUpsOnly("- [ ] **1. Add it**\n- [ ] **RF-aa11** (x): y")).toBe(false);
    expect(isFollowUpsOnly("- [ ] **1. Add it**")).toBe(false);
  });

  const list = ["DEVELOPMENT-TASKLIST.md", "PLAN.md", "docs/TODO.md"];
  const onlyRf = (p: string) => p === "DEVELOPMENT-TASKLIST.md";

  it("never defaults to a follow-ups-only file", () => {
    expect(pickDefaultPlan(list, { followUpsOnly: onlyRf })).toBe("PLAN.md");
    expect(pickDefaultPlan(["DEVELOPMENT-TASKLIST.md", "docs/TODO.md"], { followUpsOnly: onlyRf })).toBe(
      "docs/TODO.md",
    );
  });

  it("prefers the saved file, then a file with a run, then PLAN.md", () => {
    expect(pickDefaultPlan(list, { saved: "docs/TODO.md", followUpsOnly: onlyRf })).toBe("docs/TODO.md");
    expect(pickDefaultPlan(list, { withRuns: ["docs/TODO.md"], followUpsOnly: onlyRf })).toBe("docs/TODO.md");
    expect(pickDefaultPlan(list, {})).toBe("PLAN.md");
    expect(pickDefaultPlan(["A.md", "PLAN.md"], {})).toBe("PLAN.md");
    expect(pickDefaultPlan([], {})).toBe("");
  });

  it("prefers a file with numbered steps over a PLAN.md without any (bank b8)", () => {
    const files = ["content/plugins/imagecrush/PLAN.md", "content/plugins/qp-auth/PLAN-1-BUILD.md"];
    const noSteps = (p: string) => p.endsWith("imagecrush/PLAN.md");
    expect(pickDefaultPlan(files, { noSteps })).toBe("content/plugins/qp-auth/PLAN-1-BUILD.md");
    // With no file holding steps, PLAN.md still comes first.
    expect(pickDefaultPlan(["A.md", "PLAN.md"], { noSteps: () => true })).toBe("PLAN.md");
    // The owner's own pick always wins.
    expect(pickDefaultPlan(files, { saved: files[0], noSteps })).toBe(files[0]);
    expect(hasNoSteps("- [ ] **1. Add it**")).toBe(false);
    expect(hasNoSteps("- Add it\n- Then that")).toBe(true);
  });
});
