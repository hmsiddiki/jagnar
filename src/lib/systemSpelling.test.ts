import { describe, expect, it, vi } from "vitest";
vi.mock("@tauri-apps/api/core", () => ({ invoke: vi.fn() }));
import { spellingPart, wordAt } from "./systemSpelling";

describe("the word under a right-click (Mac, Linux)", () => {
  const text = "I am unbeliveable, don't 42 l'été";
  it("is found at its start, inside and right after it", () => {
    const at = text.indexOf("unbeliveable");
    for (const i of [at, at + 4, at + 12])
      expect(wordAt(text, i)).toEqual({ word: "unbeliveable", start: at, end: at + 12 });
  });
  it("keeps apostrophes inside a word and any script's letters", () => {
    expect(wordAt(text, text.indexOf("don't") + 2)?.word).toBe("don't");
    expect(wordAt(text, text.length - 1)?.word).toBe("l'été");
    expect(wordAt("'quoted'", 3)?.word).toBe("quoted");
  });
  it("is no word on spaces between words or on digits", () => {
    expect(wordAt("a  b", 2)).toBeNull();
    expect(wordAt(text, text.indexOf("42") + 1)).toBeNull();
    expect(wordAt("", 0)).toBeNull();
  });
});

describe("the spelling part of the menu", () => {
  const w = { word: "unbeliveable", start: 5, end: 17 };
  const noop = () => {};
  it("is empty for a word spelled right", () => {
    expect(spellingPart(w, { wrong: false, fixes: [] }, noop, noop)).toEqual([]);
  });
  it("lists at most six fixes, then Add to dictionary; a pick puts that fix in", () => {
    const put = vi.fn();
    const part = spellingPart(w, { wrong: true, fixes: ["a", "b", "c", "d", "e", "f", "g"] }, put, noop) as unknown as {
      label: string;
      action: () => void;
    }[][];
    expect(part[0].map((i) => i.label)).toEqual(["a", "b", "c", "d", "e", "f"]);
    expect(part[1][0].label).toBe("Add to dictionary");
    part[0][1].action();
    expect(put).toHaveBeenCalledWith("b");
  });
  it("says so when the checker has no fix", () => {
    const part = spellingPart(w, { wrong: true, fixes: [] }, noop, noop) as unknown as {
      label: string;
      disabled?: boolean;
    }[][];
    expect(part[0][0]).toMatchObject({ label: "No spelling fixes", disabled: true });
  });
});
