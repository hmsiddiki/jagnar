import { describe, expect, it } from "vitest";
import type { JudgeLine } from "$lib/api";
import { EMPTY_LOG, lineLabel, lineText, lineTone, mergePage, openQuestion } from "./judgeTimeline";

const line = (id: number, kind: JudgeLine["kind"] = "chat", more: Partial<JudgeLine> = {}): JudgeLine => ({
  id,
  at: 1000 + id,
  kind,
  state: kind === "chat" ? "owner" : "",
  step: null,
  text: `line ${id}`,
  itemId: null,
  ...more,
});

describe("judge timeline merge", () => {
  it("appends a page read after lastId", () => {
    let log = mergePage(EMPTY_LOG, { lines: [line(2), line(5)], lastId: 6 });
    log = mergePage(log, { lines: [line(9)], lastId: 9 });
    expect(log.lines.map((l) => l.id)).toEqual([2, 5, 9]);
    expect(log.lastId).toBe(9);
  });

  it("never adds a line twice when two reads overlap", () => {
    let log = mergePage(EMPTY_LOG, { lines: [line(2), line(5)], lastId: 5 });
    log = mergePage(log, { lines: [line(5), line(7)], lastId: 7 });
    log = mergePage(log, { lines: [line(7)], lastId: 7 });
    expect(log.lines.map((l) => l.id)).toEqual([2, 5, 7]);
  });

  it("an older answer arriving late never moves lastId back", () => {
    let log = mergePage(EMPTY_LOG, { lines: [line(3)], lastId: 10 });
    log = mergePage(log, { lines: [line(1)], lastId: 4 });
    expect(log.lastId).toBe(10);
    expect(log.lines.map((l) => l.id)).toEqual([1, 3]);
  });

  it("a page with only skipped step work moves lastId on and keeps the lines", () => {
    const log = mergePage(EMPTY_LOG, { lines: [line(1)], lastId: 1 });
    const next = mergePage(log, { lines: [], lastId: 40 });
    expect(next.lines).toBe(log.lines);
    expect(next.lastId).toBe(40);
    expect(mergePage(next, { lines: [], lastId: 40 })).toBe(next);
  });
});

describe("judge timeline labels", () => {
  it("labels each kind", () => {
    expect(lineLabel({ kind: "step_started", state: "started", step: "3" })).toBe("Step 3 started");
    expect(lineLabel({ kind: "step_done", state: "done", step: "3" })).toBe("Step 3 done");
    expect(lineLabel({ kind: "blocked", state: "blocked", step: "4" })).toBe("Step 4 blocked");
    expect(lineLabel({ kind: "blocked", state: "settled", step: "4" })).toBe("Step 4 unblocked by the judge");
    expect(lineLabel({ kind: "asked", state: "asked", step: "2" })).toBe("Step 2 asked the judge");
    expect(lineLabel({ kind: "asked", state: "answered", step: "2" })).toBe("Judge answered");
    expect(lineLabel({ kind: "told", state: "told", step: "5" })).toBe("Told step 5");
    expect(lineLabel({ kind: "told", state: "replied", step: "5" })).toBe("Step 5 replied");
    expect(lineLabel({ kind: "told", state: "which", step: null })).toBe("Which step?");
    expect(lineLabel({ kind: "rule_saved", state: "saved", step: null })).toBe("Saved for this plan");
    expect(lineLabel({ kind: "change", state: "proposed", step: null })).toBe("Plan change proposed");
    expect(lineLabel({ kind: "question", state: "open", step: null })).toBe("Question for you");
    expect(lineLabel({ kind: "chat", state: "owner", step: null })).toBe("You");
    expect(lineLabel({ kind: "chat", state: "judge", step: null })).toBe("Judge");
    expect(lineLabel({ kind: "step_started", state: "started", step: null })).toBe("Started");
  });

  it("gives each kind its icon group", () => {
    expect(lineTone({ kind: "rule_saved" })).toBe("rule");
    expect(lineTone({ kind: "question" })).toBe("question");
    expect(lineTone({ kind: "step_done" })).toBe("done");
  });

  it("a saved rule always reads 'Saved for this plan: ...'", () => {
    expect(lineText({ kind: "rule_saved", state: "saved", text: "aloelo.dev is localhost" })).toBe(
      "Saved for this plan: aloelo.dev is localhost",
    );
    expect(lineText({ kind: "rule_saved", state: "saved", text: "Saved for this plan: x" })).toBe(
      "Saved for this plan: x",
    );
  });

  it("shows a question's card only while its Inbox item is open", () => {
    const q = line(4, "question", { state: "open", itemId: "i1" });
    expect(openQuestion(q, new Set(["i1"]))).toBe(true);
    expect(openQuestion(q, new Set())).toBe(false);
    expect(openQuestion({ ...q, state: "answered" }, new Set(["i1"]))).toBe(false);
  });
});
