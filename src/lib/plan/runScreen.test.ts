import { describe, expect, it } from "vitest";
import {
  afterFailedRead,
  meterLine,
  clock,
  FOLDED_LINES,
  latestLines,
  PLAIN_MAX,
  plainLine,
  plainText,
  viewShown,
  doingLine,
  groups,
  headline,
  laneColumns,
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
    expect(doingLine(d)).toBe("Step 2 · Release list · fast: Writing the template");
    expect(doingLine({ ...d, model: "" })).toBe("Step 2 · Release list: Writing the template");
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

  it("shows the slim meter of a step in one plain line, nothing when none was kept", () => {
    const m = {
      sessions: 3,
      input: 1400,
      cacheWrite: 600,
      cacheRead: 10_000,
      output: 200,
      usd: 0.04,
      startMax: 20_310,
      indexCalls: 2,
      wholeReads: 2,
      outlined: 2,
      fetchedBack: 2,
    };
    const line = meterLine(m);
    expect(line).toContain("3 sessions, start 20k");
    expect(line).toContain("cache write 600");
    expect(line).toContain("index 2, whole reads 2 (2 outlined)");
    expect(line).toContain("fetched back 2");
    expect(meterLine(undefined)).toBe("");
    const none = {
      ...m,
      sessions: 0,
      input: 0,
      cacheWrite: 0,
      cacheRead: 0,
      output: 0,
      indexCalls: 0,
      wholeReads: 0,
      fetchedBack: 0,
    };
    expect(meterLine(none)).toBe("");
  });

  it("shows spend as information, never as a question or a limit", () => {
    const p = { step: "3", title: "Mail", status: "working", runUsd: 0.5, usd: 1.25, atWork: true };
    const text = spendLine(p);
    expect(text).toBe("Step 3 · Mail (at work): $0.50 this run · $1.25 in all runs");
    expect(spendLine({ ...p, usd: 0.5, atWork: false })).toBe("Step 3 · Mail: $0.50 this run");
    expect(spendLine({ ...p, usd: 0.5, atWork: false, runTokens: 12_400, runSecs: 185 })).toBe(
      "Step 3 · Mail: $0.50 this run · 12k tokens · 3 min",
    );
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

  it("keeps the run's lines in one group when a plan line comes in the middle", () => {
    const g = groups([line(1, "run-a"), line(2, null), line(3, "run-a"), line(4, null)], "run-a");
    expect(g.map((x) => [x.title, x.lines.map((l) => l.id)])).toEqual([
      ["This run", [1, 3]],
      ["Plan", [2, 4]],
    ]);
  });
});

describe("the folded run view", () => {
  it("shows the newest few lines of the run at work", () => {
    const lines = [line(1, null), ...Array.from({ length: 9 }, (_, i) => line(i + 2, "run-a")), line(11, null)];
    expect(FOLDED_LINES).toBeGreaterThanOrEqual(4);
    expect(FOLDED_LINES).toBeLessThanOrEqual(5);
    expect(latestLines(lines, "run-a").map((l) => l.id)).toEqual([6, 7, 8, 9, 10]);
    expect(latestLines(lines.slice(0, 3), "run-a").map((l) => l.id)).toEqual([2, 3]);
  });

  it("falls back to the newest lines of all when no run has lines", () => {
    const lines = [line(1, null), line(2, "old"), line(3, null)];
    expect(latestLines(lines, null).map((l) => l.id)).toEqual([1, 2, 3]);
    expect(latestLines(lines, "run-new", 2).map((l) => l.id)).toEqual([2, 3]);
    expect(latestLines([], "run-a")).toEqual([]);
  });

  it("stays shown while a run works, folded or not, even before its first line", () => {
    expect(viewShown(true, screen(), [])).toBe(true);
    expect(viewShown(true, screen({ run: null }), [line(1, null)])).toBe(true);
    expect(viewShown(true, screen({ run: null }), [])).toBe(false);
    expect(viewShown(false, screen(), [line(1, "r")])).toBe(false);
    expect(viewShown(true, null, [])).toBe(false);
  });

  it("keeps what it showed after one failed read in a run, and clears it for another plan", () => {
    const s = screen();
    expect(afterFailedRead(s, false, null)).toBe(s);
    expect(afterFailedRead(true, false, false)).toBe(true);
    expect(afterFailedRead(s, true, null)).toBeNull();
  });
});

describe("timeline lines in plain words", () => {
  const at = 14 * 3600 + 2 * 60;
  const ev = (event: string, text: string, step = "", actor = "runner"): TimelineLine => ({
    id: 1,
    at,
    runId: "r",
    actor,
    event,
    step,
    text,
  });

  it("leaves the step's number out of the words when the row shows it", () => {
    expect(plainLine(ev("step_started", "step 3 started (claude-sonnet-5-5)", "3"), "UTC")).toBe(
      "14:02  Step 3 · Started (Sonnet 5.5)",
    );
    expect(plainLine(ev("step_done", "step 3 done", "3"), "UTC")).toBe("14:02  Step 3 · Done");
    expect(plainLine(ev("run_started", "runner v2"), "UTC")).toBe("14:02  The run started");
  });

  it("names who did it when it is not the runner", () => {
    expect(plainLine(ev("chat_owner", "use the staging key", "2", "owner"), "UTC")).toBe(
      "14:02  Step 2 · You: Use the staging key",
    );
    expect(plainLine(ev("judge_verdict", "the step is done", "2", "judge"), "UTC")).toBe(
      "14:02  Step 2 · Judge: The step is done",
    );
  });

  it("drops file paths, keeping only a file's name", () => {
    expect(plainText("wrote /e/Wnmp/www/qp-auth/includes/login.php and the test", "", "")).toBe(
      "Wrote login.php and the test",
    );
    expect(plainText("could not read E:\\Wnmp\\www\\qpfixbase\\config.php")).toBe("Could not read config.php");
    expect(plainText("cleaned /tmp/jagnar-run/scratch/")).toBe("Cleaned a folder");
    expect(plainText("read and/or write the form")).toBe("Read and/or write the form");
  });

  it("drops ids and long hashes", () => {
    expect(plainText("session 3f2a9c1d7b8e resumed")).toBe("Session resumed");
    expect(plainText("copy 123e4567-e89b-12d3-a456-426614174000 made")).toBe("Copy made");
    expect(plainText("return point at 1733822400 kept")).toBe("Return point kept");
  });

  it("says a local test page plainly and keeps a short command", () => {
    expect(plainText("opened http://localhost:8080/wp-admin/login.php")).toBe("Opened a local page");
    expect(plainText("may `php -S 127.0.0.1:8000` run? yes")).toBe("May php -S 127.0.0.1:8000 run? yes");
    expect(plainText("may `cp /e/Wnmp/www/a/b.php $T && rm -rf /e/Wnmp/www/a/tmp` run? no")).toBe(
      "May a command run? no",
    );
  });

  it("keeps only what happened, short, with the rest behind details", () => {
    expect(
      plainText("step 4: plan change 2 touches it; at this safe point its session writes its handover", "", "4"),
    ).toBe("Plan change 2 touches it");
    const long = plainText("the checks ran ".repeat(20));
    expect(long.length).toBeLessThanOrEqual(PLAIN_MAX);
    expect(long.endsWith("…")).toBe(true);
  });

  it("gives plain words for record-only lines", () => {
    expect(plainText("saved files and DB; kept before every run", "return_point")).toBe(
      "Saved an undo point for the whole run",
    );
    expect(plainText("none for this run: no disk", "return_point")).toBe("No undo point this time; the run goes on");
    expect(plainText("", "gate_read")).toBe("Gate read");
  });

  it("shows the lanes side by side, each with its step's own newest lines", () => {
    const doing = (step: string, lane: number | null) => ({
      step,
      title: `Step ${step}`,
      model: "",
      since: null,
      now: "working",
      actor: "runner",
      at: null,
      lane,
    });
    const run = "run-abcdef123456";
    const lines = [
      line(1, run, "step 4 starts in lane 2", "4"),
      line(2, run, "step 3 starts in lane 1", "3"),
      line(3, "old", "an older run", "3"),
      line(4, run, "the run", ""),
      ...Array.from({ length: 7 }, (_, i) => line(5 + i, run, `work ${i}`, "3")),
    ];
    const cols = laneColumns(screen({ doing: [doing("4", 2), doing("3", 1)] }), lines, run);
    expect(cols.map((c) => [c.lane, c.doing.step])).toEqual([
      [1, "3"],
      [2, "4"],
    ]);
    expect(cols[0].lines.length).toBe(FOLDED_LINES);
    expect(cols[0].lines.every((l) => l.step === "3" && l.runId === run)).toBe(true);
    expect(cols[1].lines.map((l) => l.id)).toEqual([1]);
    // One step at work, or steps without lanes (an older core): the one-lane view stays.
    expect(laneColumns(screen({ doing: [doing("3", 1)] }), lines, run)).toEqual([]);
    expect(laneColumns(screen({ doing: [doing("3", null), doing("4", null)] }), lines, run)).toEqual([]);
    expect(laneColumns(null, lines, run)).toEqual([]);
  });
});
