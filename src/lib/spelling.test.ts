import { describe, expect, it } from "vitest";
import { nativeSpellingMenu } from "./spelling";

describe("right-click in a text field", () => {
  it("baseline: a field that checks spelling gets the browser's menu, so misspelled words show their fixes", () => {
    expect(nativeSpellingMenu({ tagName: "TEXTAREA", spellcheck: true })).toBe(true);
    expect(nativeSpellingMenu({ tagName: "INPUT", type: "text", spellcheck: true })).toBe(true);
  });

  it("fields without spelling (paths, codes, keys) keep Jagnar's menu", () => {
    expect(nativeSpellingMenu({ tagName: "INPUT", type: "text", spellcheck: false })).toBe(false);
    expect(nativeSpellingMenu({ tagName: "INPUT", type: "password", spellcheck: true })).toBe(false);
    expect(nativeSpellingMenu({ tagName: "TEXTAREA", spellcheck: true, readOnly: true })).toBe(false);
    expect(nativeSpellingMenu(null)).toBe(false);
  });
});
