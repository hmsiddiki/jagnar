import { describe, expect, it } from "vitest";
import { followAfterScroll } from "./chatScroll";

describe("the chat following new activity", () => {
  const at = (top: number, lastTop: number) => ({ top, lastTop, height: 2000, client: 500 });

  it("follows near the bottom", () => {
    expect(followAfterScroll(false, at(1480, 1000))).toBe(true);
  });

  it("stops when the reader scrolls up", () => {
    expect(followAfterScroll(true, at(1200, 1500))).toBe(false);
  });

  it("goes on when an image loads and the view is moved down to keep its place", () => {
    // Following at the bottom (top 1500 of 2000); an image grew the chat by 160 px and the view moved with it.
    expect(followAfterScroll(true, { top: 1540, lastTop: 1500, height: 2160, client: 500 })).toBe(true);
  });

  it("scrolled up to read, a move down short of the bottom does not follow again", () => {
    expect(followAfterScroll(false, at(900, 800))).toBe(false);
  });
});
