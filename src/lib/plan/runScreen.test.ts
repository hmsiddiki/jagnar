import { describe, expect, it } from "vitest";
import {
  clock,
  doingLine,
  groups,
  headline,
  lineText,
  live,
  mergeLines,
  newestId,
  since,
  spendLine,
  spendTotal,
  waitingTitle,
  waitingYours,
  type RunScreen,
  type TimelineLine,
  type Waiting,
} from "./runScreen";

function screen(over: Partial<RunScreen> = {}): RunScreen {
  return {
    planId: 1,
    title: "Theme release",
    planStatus: "running",
    run: { id: "run-abcdef123456", status: "running", startedAt: 1000, endedAt: null },
    doing: [],
    waiting: [],
    spend: [],
    runUsd: 0,
    usd: 0,
    lastEvent: 0,
    ...over,
  };
}

function line(id: number, runId: string | null, text = `line ${id}`, step = ""): TimelineLine {
  return { id, at: 0, runId, actor: "runner", event: "progress", step, text };
}

function waiting(over: Partial<Waiting>): Waiting {
  return { kind: "blocker", step: "", text: "", yours: "", inbox: null, ...over };
}

describe("run screen", () => {
  it("keeps reading only while a run is at work", () => {
    expect(live(screen())).toBe(true);
    expect(live(screen({ run: { id: "r", status: "finished", startedAt: 0, endedAt: 5 } }))).toBe(false);
    expect(live(screen({ run: null }))).toBe(false);
    expect(live(null)).toBe(false);
  });

  it("says plainly whether the plan is running", () => {
    expect(headline(screen(), 1000 + 125)).toBe("Running for 2 min.");
    expect(headline(screen({ run: null }), 0)).toBe("Not run yet.");
    expect(headline(screen({ run: { id: "r", status: "set_aside_all", startedAt: 0, endedAt: 1 } }), 9)).toBe(
      "The last run ended: set aside all.",
    );
  });

  it("writes time spans in plain words", () => {
    expect(since(100, 120)).toBe("just now");
    expect(since(0, 60 * 61)).toBe("1 h 1 min");
    expect(since(50, 10)).toBe("just now");
  });

  it("shows what a step is doing with its model", () => {
    const d = {
      step: "2",
      title: "Release list",
      model: "fast",
      since: 1,
      now: "writing the template",
      actor: "agent",
      at: 1,
    };
    expect(doingLine(d)).toBe("Step 2 · Release list · fast: writing the template");
    expect(doingLine({ ...d, model: "" })).toBe("Step 2 · Release list: writing the template");
  });

  it("titles waiting lines and says when there is nothing for the owner to do", () => {
    expect(waitingTitle(waiting({ kind: "blocker", step: "4" }))).toBe("Needs you · step 4");
    expect(waitingTitle(waiting({ kind: "start_form" }))).toBe("Start form");
    expect(waitingYours(waiting({ kind: "limit" }))).toContain("goes on by itself");
    expect(waitingYours(waiting({ kind: "blocker", yours: "Answer it in the Inbox." }))).toBe(
      "Answer it in the Inbox.",
    );
    expect(waitingYours(waiting({ kind: "set_aside" }))).toBe("");
  });

  it("shows spend as information, never as a question or a limit", () => {
    const p = { step: "3", title: "Mail", status: "working", runUsd: 0.5, usd: 1.25, atWork: true };
    const text = spendLine(p);
    expect(text).toBe("Step 3 · Mail (at work): $0.50 this run · $1.25 in all runs");
    expect(spendLine({ ...p, usd: 0.5, atWork: false })).toBe("Step 3 · Mail: $0.50 this run");
    expect(spendTotal(screen({ runUsd: 2, usd: 2 }))).toBe("Spent $2.00 this run");
    for (const t of [text, spendTotal(screen({ runUsd: 2, usd: 3 }))]) {
      expect(t).not.toMatch(/\?|limit|budget|left/i);
    }
  });

  it("adds new timeline lines in order and never twice", () => {
    const shown = [line(1, null), line(2, "r1")];
    const merged = mergeLines(shown, [line(4, "r1"), line(2, "r1", "again"), line(3, "r1")]);
    expect(merged.map((l) => l.id)).toEqual([1, 2, 3, 4]);
    expect(merged[1].text).toBe("again");
    expect(newestId(merged)).toBe(4);
    expect(newestId([])).toBe(0);
  });

  it("reads any number of lines with no cap", () => {
    const many = Array.from({ length: 5000 }, (_, i) => line(i + 1, "r1"));
    expect(mergeLines([], many)).toHaveLength(5000);
  });

  it("groups lines by run in the order they came", () => {
    const g = groups(
      [line(1, null), line(2, "old-run-1234567"), line(3, "run-abcdef123456"), line(4, "run-abcdef123456")],
      "run-abcdef123456",
    );
    expect(g.map((x) => [x.title, x.lines.length])).toEqual([
      ["Plan", 1],
      ["Run old-run-", 1],
      ["This run", 2],
    ]);
  });

  it("writes a timeline row with time, who, step and what happened", () => {
    expect(clock(14 * 3600 + 2 * 60, "UTC")).toBe("14:02");
    const l = { ...line(1, "r1", "step 12 started", "12"), at: 14 * 3600 + 2 * 60 };
    expect(lineText(l, "UTC")).toBe("14:02  runner · step 12  step 12 started");
    expect(lineText({ ...l, step: "" }, "UTC")).toBe("14:02  runner  step 12 started");
  });
});
