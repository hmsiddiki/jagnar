import { describe, expect, it } from "vitest";
import { lastAnswer, speakable } from "./speakable";
import type { Item } from "./events";

describe("read aloud (step 56)", () => {
  it("says code blocks as skipped and keeps the words around them", () => {
    const md = "Run this:\n\n```sh\ncargo test\nnpm test\n```\n\nThen look.";
    expect(speakable(md)).toBe("Run this:\n\nCode block skipped.\n\nThen look.");
    expect(speakable("Start:\n```\nnever closed")).toBe("Start:\n\nCode block skipped.");
  });

  it("leaves out markdown marks, says links by their words", () => {
    const md = [
      "## The fix",
      "- [x] **Bold** and _soft_ words",
      "1. See [the docs](https://example.com/docs) or https://example.com",
      "> quoted `snake_case` name",
      "| a | b |",
      "|---|---|",
      "| 1 | 2 |",
      "![chart](x.png)",
      "---",
    ].join("\n");
    expect(speakable(md)).toBe(
      [
        "The fix",
        "Bold and soft words",
        "See the docs or a link",
        "quoted snake_case name",
        "a, b",
        "",
        "1, 2",
        "Picture: chart.",
      ].join("\n"),
    );
  });

  it("reads the agent's words after the last message, not tools or text still being written", () => {
    const items: Item[] = [
      { kind: "user", id: "u1", text: "first" },
      { kind: "text", id: "t1", text: "old answer" },
      { kind: "user", id: "u2", text: "second" },
      { kind: "text", id: "t2", text: "Looking." },
      { kind: "tool", id: "x", name: "Read", summary: "", file: null, state: "done", result: "" } as Item,
      { kind: "text", id: "t3", text: "Found it." },
      { kind: "text", id: "t4", text: "still typ", live: true },
    ];
    expect(lastAnswer(items)).toBe("Looking.\n\nFound it.");
    expect(lastAnswer([{ kind: "text", id: "a", text: "Hello." }])).toBe("Hello.");
    expect(lastAnswer([{ kind: "user", id: "u", text: "hi" }])).toBe("");
  });
});
