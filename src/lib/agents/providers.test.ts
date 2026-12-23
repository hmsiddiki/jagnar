import { afterEach, describe, expect, it } from "vitest";
import { CLAUDE_CODE, modelLabel } from "./providers";
import { claudeModels } from "./claudeModelsState.svelte";

afterEach(() => {
  claudeModels.current = null;
  claudeModels.release = [];
});

describe("Claude Code's model list", () => {
  it("uses the built-in list until Claude Code answers", () => {
    expect(CLAUDE_CODE.models.map((m) => m.id)).toEqual([
      "claude-fable-5-2",
      "claude-opus-5-6",
      "claude-sonnet-5-6",
      "claude-haiku-5-5",
    ]);
    expect(CLAUDE_CODE.defaultModel).toBe("claude-sonnet-5-6");
    expect(CLAUDE_CODE.moreModels?.every((m) => m.older)).toBe(true);
  });

  it("follows Claude Code's answer: a new model needs no Jagnar update", () => {
    claudeModels.current = [
      { value: "opus", id: "claude-opus-5-7", label: "Opus 5.7", family: "opus" },
      { value: "sonnet", id: "claude-sonnet-5-7", label: "Sonnet 5.7", family: "sonnet" },
    ];
    expect(CLAUDE_CODE.models.map((m) => m.id)).toEqual(["claude-opus-5-7", "claude-sonnet-5-7"]);
    expect(CLAUDE_CODE.defaultModel).toBe("claude-sonnet-5-7");
    // Priced at its family's newest known price.
    expect(CLAUDE_CODE.models[0].price).toEqual([4, 20]);
    expect(CLAUDE_CODE.moreModels?.map((m) => m.id)).toEqual([
      "claude-opus-5-6",
      "claude-opus-5-5",
      "claude-sonnet-5-6",
      "claude-sonnet-5-5",
    ]);
  });

  it("names any id in the table, also ones no longer offered", () => {
    expect(modelLabel(CLAUDE_CODE, "claude-opus-5")).toBe("Opus 5");
    expect(modelLabel(CLAUDE_CODE, "claude-fable-5-1")).toBe("Fable 5.1");
    expect(modelLabel(CLAUDE_CODE, "claude-haiku-4-5")).toBe("Haiku 4.5");
    expect(modelLabel(CLAUDE_CODE, "claude-unknown-1")).toBe("claude-unknown-1");
    claudeModels.release = [
      { id: "claude-sonnet-4", label: "Sonnet 4", family: "sonnet", price: [3, 15], status: "retired" },
    ];
    expect(modelLabel(CLAUDE_CODE, "claude-sonnet-4")).toBe("Sonnet 4");
  });
});
