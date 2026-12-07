import { describe, expect, it } from "vitest";
import {
  changedText,
  checkText,
  chosenText,
  duration,
  itemText,
  lists,
  reportHeadline,
  riskTitle,
  stepCost,
  type CheckLine,
  type RunReport,
} from "./runReport";

function report(over: Partial<RunReport> = {}): RunReport {
  return {
    planId: 1,
    title: "Theme release",
    run: { id: "r1", status: "waiting", startedAt: 1000, endedAt: 1600 },
    ended: true,
    status: "waiting",
    message: "",
    steps: [
      {
        step: "1",
        title: "Settings page",
        status: "done",
        doneHere: true,
        evidence: ["tests: 4 passed"],
        checks: [],
        usd: 0.25,
        secs: 300,
      },
      { step: "2", title: "Mail", status: "set_aside", doneHere: false, evidence: [], checks: [], usd: 0, secs: 0 },
    ],
    setAside: [{ step: "2", text: "needs the mail password" }],
    left: [],
    notVerified: [],
    known: [],
    cleanStart: "everything passes at the start",
    findings: [],
    decisions: [{ step: "1", text: "decided for you: table opts, because it exists" }],
    eyes: [{ step: "", text: "the site looks right" }],
    planChecks: [],
    spend: [],
    runUsd: 0.25,
    usd: 0.25,
    secs: 600,
    changed: { files: [{ path: "a.rs", kind: "changed" }], read: true, from: "the copy" },
    risk: { level: "medium", reasons: ["part of the plan is not done"], how: "Judged by code." },
    end: { choices: [], chosen: null, copy: null, git: "No PR is offered: no git." },
    ...over,
  };
}

const check = (over: Partial<CheckLine> = {}): CheckLine => ({
  kind: "tests",
  what: "`cargo test` passes with at least 3 tests",
  result: "passed",
  ran: 4,
  failed: 0,
  output: "",
  at: 1,
  ...over,
});

describe("run report helpers", () => {
  it("says how the run ended, with what is not done, time and cost", () => {
    expect(reportHeadline(report())).toBe(
      "The run ended (waiting): 1 step done in this run, 1 not done. It took 10 min and cost $0.25.",
    );
    expect(reportHeadline(report({ ended: false }))).toContain("still at work");
  });

  it("writes durations in plain words", () => {
    expect(duration(40)).toBe("40 s");
    expect(duration(180)).toBe("3 min");
    expect(duration(3900)).toBe("1 h 5 min");
    expect(duration(-5)).toBe("0 s");
  });

  it("shows a check's result and test count", () => {
    expect(checkText(check())).toBe("`cargo test` passes with at least 3 tests: passed (4 ran, 0 failed)");
    expect(checkText(check({ kind: "eyes", what: "the logo", result: "eyes", ran: null, failed: null }))).toBe(
      "the logo: for a person to check",
    );
    expect(checkText(check({ result: "not_run", ran: null }))).toContain("not run yet");
  });

  it("names the step of a line, or the plan", () => {
    expect(itemText({ step: "2", text: "x" })).toBe("Step 2: x");
    expect(itemText({ step: "", text: "y" })).toBe("The plan: y");
  });

  it("lists the step parts in order, empty ones included for the window to skip", () => {
    const l = lists(report());
    expect(l.map((p) => p.title)).toEqual([
      "Set aside",
      "Not done yet",
      "Not proved",
      "For a person to check",
      "Decided for you",
      "Review findings",
    ]);
    expect(l[3].items).toHaveLength(1);
  });

  it("says what changed, or why it could not be read", () => {
    expect(changedText(report().changed)).toBe("1 file changed (read from the copy).");
    expect(changedText({ files: [], read: true, from: "x" })).toBe("Nothing changed.");
    expect(changedText({ files: [], read: false, from: "no record" })).toBe(
      "What changed could not be read: no record.",
    );
  });

  it("shows the risk, a step's cost and the owner's choice", () => {
    expect(riskTitle(report().risk)).toBe("Merge risk: medium");
    expect(stepCost(report().steps[0])).toBe("$0.25 · 5 min");
    expect(chosenText(null)).toBe("");
    expect(chosenText({ choice: "keep", said: "Kept the work on the copy.", url: "", at: 1 })).toBe(
      "Your choice: Kept the work on the copy.",
    );
  });
});
