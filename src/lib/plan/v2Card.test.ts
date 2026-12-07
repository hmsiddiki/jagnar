import { describe, expect, it } from "vitest";
import { v2Args, v2Form, v2Project, v2Settled, v2WordsAct } from "./v2Card";
import type { InboxItem } from "$lib/stores/inbox.svelte";

const item = (form: unknown, extra: Partial<InboxItem> = {}) =>
  ({ form, key: null, source: null, open: null, ...extra }) as unknown as InboxItem;

describe("runner v2 cards in the Inbox", () => {
  it("reads a blocker's form", () => {
    const f = v2Form(
      item({ type: "blocker", blocker_id: 7, kind: "secret", answers: ["enter it", "skip", 3], secret: "API_KEY" }),
    );
    expect(f).toEqual({
      type: "blocker",
      blockerId: 7,
      kind: "secret",
      answers: ["enter it", "skip"],
      card: "",
      secret: "API_KEY",
    });
  });

  it("reads a plan change's form", () => {
    expect(v2Form(item({ type: "plan_change", change_id: 3, card: "Drop step 4. Confirm?" }))).toEqual({
      type: "plan_change",
      changeId: 3,
      card: "Drop step 4. Confirm?",
    });
  });

  it("leaves every other form alone", () => {
    expect(v2Form(item({ choices: [{ id: "yes", label: "Yes" }] }))).toBeNull();
    expect(v2Form(item(null))).toBeNull();
    expect(v2Form(item({ type: "blocker" }))).toBeNull();
  });

  it("finds the card's project and builds the master's arguments", () => {
    expect(v2Project(item(null, { source: { project: "p1" } as never }))).toBe("p1");
    expect(v2Project(item(null, { open: { label: "x", view: "plan", projectId: "p2" } as never }))).toBe("p2");
    const b = v2Form(item({ type: "blocker", blocker_id: 7, answers: [] }))!;
    expect(v2Args("p1", b, "choose", { index: 1, value: "" })).toEqual({
      projectId: "p1",
      blockerId: 7,
      act: "choose",
      index: 1,
      value: "",
    });
    const c = v2Form(item({ type: "plan_change", change_id: 3 }))!;
    expect(v2Args("p1", c, "leave")).toEqual({ projectId: "p1", changeId: 3, act: "leave" });
  });

  it("says when a card is settled and what typed words do", () => {
    expect(v2Settled({ kind: "resolved", text: "" })).toBe(true);
    expect(v2Settled({ kind: "applied", text: "" })).toBe(true);
    expect(v2Settled({ kind: "card", text: "" })).toBe(false);
    expect(v2Settled({ kind: "ask", text: "" })).toBe(false);
    expect(v2WordsAct(v2Form(item({ type: "blocker", blocker_id: 1 }))!)).toBe("reply");
    expect(v2WordsAct(v2Form(item({ type: "plan_change", change_id: 1 }))!)).toBe("say");
  });
});
