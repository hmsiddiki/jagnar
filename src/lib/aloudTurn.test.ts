import { describe, expect, it, vi } from "vitest";
import { askToRead, pickTopmost } from "./aloudTurn";

// Owner 2026-12-03: opening the Inbox read every question there aloud; "not the first one, the shown one".
describe("which talk reads its first line aloud", () => {
  it("of the talks that came into view together, only the topmost on screen reads", () => {
    vi.useFakeTimers();
    const read: string[] = [];
    askToRead(420, () => read.push("lower"));
    askToRead(120, () => read.push("top"));
    askToRead(800, () => read.push("bottom"));
    vi.advanceTimersByTime(300);
    expect(read).toEqual(["top"]);
    // One scrolled into view later reads then.
    askToRead(300, () => read.push("scrolled to"));
    vi.advanceTimersByTime(300);
    expect(read).toEqual(["top", "scrolled to"]);
    vi.useRealTimers();
  });
  it("picks nothing from nothing", () => {
    expect(pickTopmost([])).toBeNull();
  });
});
