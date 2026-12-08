import { describe, expect, it } from "vitest";
import { newcomers, questionKey, runQuestions, shownIndex } from "./runQuestions";
import type { InboxItem } from "$lib/stores/inbox.svelte";

const q = (id: string, blocker: number, extra: Record<string, unknown> = {}) =>
  ({
    id,
    at: blocker,
    type: "answer",
    status: "open",
    key: `v2-blocker:${blocker}`,
    title: `Step ${blocker} needs you`,
    form: { type: "blocker", blocker_id: blocker, kind: "owner_action", answers: ["done", "skip"] },
    source: { project: "p1", blocker },
    open: null,
    ...extra,
  }) as unknown as InboxItem;

describe("the run screen's question bubble", () => {
  it("lists only the open run questions of its project, oldest first", () => {
    const items = [
      q("b", 5, { at: 20 }),
      q("a", 4, { at: 10 }),
      q("other", 9, { source: { project: "p2" } }),
      q("done", 6, { status: "answered" }),
      q("plain", 7, { form: { choices: [] } }),
    ];
    expect(runQuestions(items, "p1").map((i) => i.id)).toEqual(["a", "b"]);
  });

  it("follows a question by its key, which stays when the computer changes the item", () => {
    const items = [q("a", 4), q("b2", 5)];
    expect(questionKey(items[1])).toBe("v2-blocker:5");
    expect(shownIndex(items, "v2-blocker:5")).toBe(1);
    expect(shownIndex(items, "gone")).toBe(0);
    expect(shownIndex(items, null)).toBe(0);
  });

  it("pulses once for a question not seen before", () => {
    let r = newcomers(new Set(), [q("a", 4)]);
    expect(r.pulse).toBe(true);
    r = newcomers(r.seen, [q("a", 4)]);
    expect(r.pulse).toBe(false);
    r = newcomers(r.seen, [q("a", 4), q("b", 5)]);
    expect(r.pulse).toBe(true);
  });
});
