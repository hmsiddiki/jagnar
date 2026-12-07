import { describe, expect, it } from "vitest";
import { READER_MS, ReaderInput, followAfterScroll, followGrowth } from "./chatScroll";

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

describe("a row growing in place", () => {
  function setup(following: boolean) {
    const fire: { resize?: () => void; rows?: () => void } = {};
    const watched: unknown[] = [];
    class Resize {
      constructor(cb: () => void) {
        fire.resize = cb;
      }
      observe(el: unknown) {
        watched.push(el);
      }
      disconnect() {}
    }
    class Mutation {
      constructor(cb: () => void) {
        fire.rows = cb;
      }
      observe() {}
      disconnect() {}
    }
    const children = [{ id: 1 }];
    const el = { children, scrollTop: 500, scrollHeight: 900, clientHeight: 400 } as unknown as HTMLElement;
    let f = following;
    followGrowth(el, () => f, { Resize, Mutation });
    return { el, fire, watched, children, stop: () => (f = false) };
  }

  it("a tool card's output coming in keeps a following chat at the bottom", () => {
    // Seen on Windows: a big tool card (screen look, command output) filled in and the chat stayed above it.
    const { el, fire } = setup(true);
    (el as { scrollHeight: number }).scrollHeight = 1400;
    fire.resize!();
    expect(el.scrollTop).toBe(1400);
  });

  it("a chat scrolled up to read keeps its place", () => {
    const { el, fire } = setup(false);
    (el as { scrollHeight: number }).scrollHeight = 1400;
    fire.resize!();
    expect(el.scrollTop).toBe(500);
  });

  it("rows added later are watched too", () => {
    const { fire, watched, children } = setup(true);
    children.push({ id: 2 });
    fire.rows!();
    expect(watched).toContainEqual({ id: 2 });
  });
});
