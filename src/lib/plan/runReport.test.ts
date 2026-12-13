import { describe, expect, it } from "vitest";
import {
  changedText,
  checkText,
  chosenText,
  duration,
  endedText,
  findingText,
  glance,
  itemText,
  judgeLine,
  judgedText,
  judgedWhy,
  lists,
  reportHeadline,
  retroHeadline,
  retroRows,
  riskTitle,
  scenarioText,
  stepCost,
  type Retro,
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
    uncheckedExtra: [],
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
    retro: null,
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
      "Waiting for you",
      "Not done yet",
      "Not proved",
      "Unchecked extra claims",
      "For a person to check",
      "Decided for you",
      "Review findings",
      "Still open",
    ]);
    expect(l[5].items).toHaveLength(1);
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
    expect(stepCost({ ...report().steps[0], tokens: 4_500 })).toBe("$0.25 · 5 min · 4.5k tokens");
    const review = { usd: 0.04, tokens: 3_000, secs: 120, turns: 2 };
    expect(stepCost({ ...report().steps[0], review })).toBe(
      "$0.25 · 5 min (reviews $0.04 · 3.0k tokens · 2 min)",
    );
    expect(chosenText(null)).toBe("");
    expect(chosenText({ choice: "keep", said: "Kept the work on the copy.", url: "", at: 1 })).toBe(
      "Your choice: Kept the work on the copy.",
    );
  });
});

describe("the retro in the report", () => {
  const retro: Retro = {
    runId: "r1",
    project: [
      {
        kind: "fact",
        text: "The test database is qc_scratch",
        part: "",
        why: "a step looked for it",
        evidence: [4],
        id: 9,
        by: "test-model",
      },
      {
        kind: "plan_change",
        text: "Migrations only add columns",
        part: "not_doing",
        why: "",
        evidence: [5, 6],
        id: 3,
        by: "test-model",
      },
    ],
    scenarios: [
      {
        id: "RS-0123456789ab",
        kind: "asked_twice",
        step: "3",
        happened: "The owner was asked for a grant twice.",
        evidence: [7, 12],
        mustHold: "The owner is never asked the same thing twice in a plan.",
        key: "asked_twice|grant",
        by: "code",
        written: true,
      },
    ],
    notTaken: [],
    readBy: "test-model",
    tasklist: "written to DEVELOPMENT-TASKLIST.md: RS-0123456789ab",
    eventId: 20,
  };

  it("shows each finding and scenario with its timeline lines", () => {
    expect(findingText(retro.project[0])).toBe(
      "Fact kept (9): The test database is qc_scratch. Why: a step looked for it Timeline 4.",
    );
    expect(findingText(retro.project[1])).toBe(
      "Brief line proposed (not doing, plan change 3, waits for your confirm): Migrations only add columns. Timeline 5, 6.",
    );
    expect(scenarioText(retro.scenarios[0])).toBe(
      "RS-0123456789ab (step 3): The owner was asked for a grant twice. Must hold: The owner is never asked the same thing twice in a plan. Timeline 7, 12.",
    );
  });

  it("gives every retro line its own key, even followups that all have id 0 (bank r71, F51)", () => {
    const followup = (text: string) => ({
      kind: "followup" as const,
      text,
      part: "",
      why: "",
      evidence: [8],
      id: 0,
      by: "test-model",
    });
    const rows = retroRows({
      ...retro,
      project: [...retro.project, followup("Dates before 1900 are not parsed"), followup("The CLI has no --help")],
    });
    expect(new Set(rows.map((r) => r.key)).size).toBe(rows.length);
    expect(rows.map((r) => r.text)).toEqual([
      findingText(retro.project[0]),
      findingText(retro.project[1]),
      "Follow-up for the project's tasklist: Dates before 1900 are not parsed. Timeline 8.",
      "Follow-up for the project's tasklist: The CLI has no --help. Timeline 8.",
      scenarioText(retro.scenarios[0]),
    ]);
  });

  it("sums the retro up in one line", () => {
    expect(retroHeadline(retro)).toBe(
      "2 for the project, 1 runner mistake; written to DEVELOPMENT-TASKLIST.md: RS-0123456789ab.",
    );
    expect(retroHeadline({ ...retro, project: [], scenarios: [] })).toBe("Nothing to learn from this run.");
    expect(report({ retro }).retro?.scenarios).toHaveLength(1);
  });

  it("says the judge's last verdict and lists what it left open", () => {
    expect(judgeLine(undefined)).toBe("");
    expect(judgeLine({ model: "big", free: false, verdict: "", stillOpen: [] })).toBe("");
    expect(judgeLine({ model: "big", free: false, verdict: "decided: done", stillOpen: [] })).toBe(
      "The judge's last verdict (on big): decided: done",
    );
    expect(judgeLine({ model: "qwen", free: true, verdict: "decided: done", stillOpen: [] })).toContain(
      "a free model: it asks you more often",
    );
    const open = lists(report({ judge: { model: "big", free: false, verdict: "x", stillOpen: ["docs"] } })).find(
      (l) => l.title === "Still open",
    );
    expect(open?.items.map(itemText)).toEqual(["The plan: docs"]);
    expect(lists(report()).find((l) => l.title === "Still open")?.items).toEqual([]);
  });

  it("says what the judge settled alone, why and what it rested on", () => {
    const j = {
      entry: 7,
      at: 0,
      step: "2",
      kind: "agent_question",
      about: "one JSON row or a table?",
      answer: "a table",
      why: "later steps query single settings",
      restsOn: "memory: the owner keeps settings in tables.",
      from: "memory",
      by: "big",
      overturned: "",
    };
    expect(judgedText(j)).toBe('Step 2: "one JSON row or a table?": a table');
    expect(judgedWhy(j)).toBe(
      "Why: later steps query single settings. It rests on your memory: the owner keeps settings in tables.",
    );
    expect(judgedText({ ...j, step: "" })).toBe('The plan: "one JSON row or a table?": a table');
    expect(judgedWhy({ ...j, why: "", restsOn: "the test output", from: "evidence" })).toBe(
      "It rests on what the runner ran and saw: the test output.",
    );
    expect(judgedWhy({ ...j, why: "", restsOn: "", from: "" })).toBe("");
    expect(report({ judged: [j] }).judged).toHaveLength(1);
  });
});

describe("the report's opening glance", () => {
  const choices = [
    { id: "apply" as const, label: "Apply", text: "copy the work into your folder" },
    { id: "keep" as const, label: "Keep", text: "leave it as it is" },
  ];

  it("opens with four short lines: done, waiting, yours and cost", () => {
    const g = glance(report({ end: { choices, chosen: null, copy: null, git: "" } }));
    expect(g.map((l) => l.kind)).toEqual(["done", "waiting", "yours", "cost"]);
    expect(g.map((l) => l.text)).toEqual([
      "Done: 1 of 2 steps in this run.",
      "Waiting: 1 set aside.",
      "For you: check 1 thing by hand, choose what happens to the work (below).",
      "Cost: $0.25 · took 10 min · merge risk medium.",
    ]);
    // A glance: every line stays short, whatever the run held.
    for (const l of g) expect(l.text.length).toBeLessThanOrEqual(90);
  });

  it("counts what waits and what is open for the owner", () => {
    const g = glance(
      report({
        left: [{ step: "3", text: "x" }],
        notVerified: [
          { step: "1", text: "y" },
          { step: "1", text: "z" },
        ],
        eyes: [],
        judge: { model: "big", free: false, verdict: "ok", stillOpen: ["a", "b"] },
      }),
    );
    expect(g[1].text).toBe("Waiting: 1 set aside, 1 not done yet, 2 not proved.");
    expect(g[2].text).toBe("For you: look at 2 open points.");
  });

  it("says nothing waits and nothing is for the owner once all is done and chosen", () => {
    const g = glance(
      report({
        steps: [report().steps[0]],
        setAside: [],
        eyes: [],
        end: {
          choices,
          chosen: { choice: "apply", said: "applied to your folder", url: "", at: 1 },
          copy: null,
          git: "",
        },
      }),
    );
    expect(g[0].text).toBe("Done: 1 of 1 step in this run.");
    expect(g[1].text).toBe("Waiting: nothing.");
    expect(g[2].text).toBe("For you: nothing. Your choice: applied to your folder");
    expect(glance(report({ steps: [] }))[0].text).toBe("Done: no steps ran.");
  });

  it("says how the run ended beside the title", () => {
    expect(endedText(report())).toBe("The run ended: waiting.");
    expect(endedText(report({ ended: false }))).toBe("The run is still at work.");
  });
});
