import { describe, expect, it } from "vitest";
import { noteFor, noteLine, releaseGuides, releaseSummary, type KnowledgeRelease } from "./knowledge";
import { BUILT_IN_GUIDES } from "./guides";

const release: KnowledgeRelease = {
  version: 2,
  published: "2026-11-30",
  note: "First release",
  parts: {
    guides: { items: [BUILT_IN_GUIDES[0]] },
    freeProviders: {
      checkedOn: "2026-11-30",
      items: [{ id: "groq", name: "Groq", how: "key", url: "https://console.groq.com/keys", note: "fast" }],
    },
    modelNotes: {
      items: [
        { model: "qwen3-coder*", good: "coding", tools: "reliable" },
        { model: "openrouter/some-model", tools: "unreliable", problems: "stops mid-answer" },
      ],
    },
    responses: {
      items: [
        { id: "a", say: "x" },
        { id: "b", say: "y" },
      ],
    },
  },
  skipped: [],
};

describe("knowledge releases (O1-K)", () => {
  it("finds a model's note by its whole id, the part after its provider, or a name start", () => {
    const notes = release.parts.modelNotes!.items;
    expect(noteFor(notes, "openrouter/some-model")?.tools).toBe("unreliable");
    expect(noteFor(notes, "ollama/qwen3-coder:30b")?.good).toBe("coding");
    expect(noteFor(notes, "omniroute/qwen3-coder-plus")?.good).toBe("coding");
    expect(noteFor(notes, "ollama/llama3")).toBeUndefined();
    expect(noteLine(noteFor(notes, "openrouter/some-model"))).toBe("tool calls often break · stops mid-answer");
    expect(noteLine(undefined)).toBe("");
  });

  it("says what it brings and keeps only guides that pass the guide check", () => {
    expect(releaseSummary(release)).toBe("1 setup guide, 1 free provider, 2 model notes, 2 smart responses");
    expect(releaseGuides(release)).toHaveLength(1);
    const broken = { ...release, parts: { guides: { items: [{ provider: "x" }] } } };
    expect(releaseGuides(broken)).toEqual([]);
    expect(releaseGuides(null)).toEqual([]);
  });
});
