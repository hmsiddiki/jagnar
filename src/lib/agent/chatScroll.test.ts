import { describe, expect, it } from "vitest";
import { READER_MS, ReaderInput, followAfterScroll } from "./chatScroll";

describe("the chat following new activity", () => {
  it("follows near the bottom", () => {
    expect(followAfterScroll(false, 10, true)).toBe(true);
  });

  it("stops when the reader scrolls away from the bottom", () => {
    expect(followAfterScroll(true, 300, true)).toBe(false);
  });

  it("goes on when the page moves by itself: another chat pulled in, an image grown 90 px", () => {
    // Seen live on Windows: the shorter chat clamped the place, the scroll event came with the chat 90 px taller.
    expect(followAfterScroll(true, 90, false)).toBe(true);
  });

  it("scrolled up to read, a move by the page does not follow again", () => {
    expect(followAfterScroll(false, 400, false)).toBe(false);
  });
});

describe("the reader's input", () => {
  it("counts for a moment, and the whole time the scroll bar is held", () => {
    const r = new ReaderInput();
    expect(r.recent(0)).toBe(false);
    r.mark(1000);
    expect(r.recent(1000 + READER_MS - 1)).toBe(true);
    expect(r.recent(1000 + READER_MS)).toBe(false);
    r.held = true;
    expect(r.recent(10_000)).toBe(true);
  });
});
