import { describe, expect, it } from "vitest";
import { clockText, localInput, whenText } from "./tasks.svelte";

describe("tasks wording (T1, T2)", () => {
  it("says when a task runs", () => {
    expect(whenText({ kind: "every", minutes: 720, from: 0 })).toBe("every 12 h");
    expect(whenText({ kind: "every", minutes: 2880, from: 0 })).toBe("every 2 d");
    expect(whenText({ kind: "every", minutes: 45, from: 0 })).toBe("every 45 min");
    expect(whenText({ kind: "daily", time: "09:00", days: [] })).toBe("daily 09:00");
    expect(whenText({ kind: "daily", time: "09:00", days: [1, 5] })).toBe("09:00 Mon, Fri");
    expect(whenText({ kind: "once", at: 0 })).toBe("once");
    expect(whenText({ kind: "manual" })).toBe("when asked");
  });

  it("round-trips a local time through the time box", () => {
    const at = new Date(2026, 11, 4, 17, 5).getTime();
    expect(localInput(at)).toBe("2026-12-04T17:05");
    expect(new Date(localInput(at)).getTime()).toBe(at);
    expect(clockText(at, at)).toMatch(/17:05/);
    expect(clockText(at, at + 3 * 86_400_000)).not.toBe(clockText(at, at));
  });
});
