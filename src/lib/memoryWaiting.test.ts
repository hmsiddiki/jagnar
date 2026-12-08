import { describe, expect, it } from "vitest";
import type { MemoryEntry } from "$lib/api";
import { waitingSuggestions } from "./memoryWaiting";

const entry = (id: string, status: string, part: string, scope = ""): MemoryEntry =>
  ({ id, status, part, scope, kind: "fact", title: id, body: "", tags: "" }) as unknown as MemoryEntry;

describe("waiting memory suggestions", () => {
  it("are every project's suggestions, so the page lists what the sidebar counts", () => {
    const all = [
      entry("a", "suggested", "project", "p1"),
      entry("b", "suggested", "project", "p2"),
      entry("c", "active", "project", "p1"),
      entry("d", "suggested", "me"),
    ];
    expect(waitingSuggestions(all).map((e) => e.id)).toEqual(["a", "b", "d"]);
  });
});
