import { describe, expect, it } from "vitest";
import { TALK_LINES_KEPT, withLine, type TalkLine } from "./voice.svelte";

describe("assistant tab conversation lines", () => {
  it("adds what was heard and what was said, in order", () => {
    let l: TalkLine[] = [];
    l = withLine(l, "you", "what time is it", 1);
    l = withLine(l, "jagnar", "It is ten past nine.", 2);
    expect(l.map((x) => [x.who, x.text])).toEqual([
      ["you", "what time is it"],
      ["jagnar", "It is ten past nine."],
    ]);
  });

  it("leaves out empty text and a repeat of the last line", () => {
    let l: TalkLine[] = withLine([], "jagnar", "Hello.", 1);
    expect(withLine(l, "jagnar", "  ", 2)).toBe(l);
    expect(withLine(l, "jagnar", "Hello. ", 3)).toBe(l);
    l = withLine(l, "you", "Hello.", 4); // the same words from the other side do count
    expect(l).toHaveLength(2);
  });

  it("keeps only the newest lines", () => {
    let l: TalkLine[] = [];
    for (let i = 0; i < TALK_LINES_KEPT + 15; i++) l = withLine(l, i % 2 ? "you" : "jagnar", `line ${i}`, i);
    expect(l).toHaveLength(TALK_LINES_KEPT);
    expect(l[0].text).toBe("line 15");
    expect(l[l.length - 1].text).toBe(`line ${TALK_LINES_KEPT + 14}`);
  });

  it("keeps a repeated line when asked (live mode: a second yes is a second answer)", () => {
    let l: TalkLine[] = withLine([], "you", "yes", 1, true);
    l = withLine(l, "you", "yes", 2, true);
    expect(l.map((x) => x.text)).toEqual(["yes", "yes"]);
  });
});
