import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("./settings.svelte", () => ({
  settings: {
    value: {
      brain: {
        providers: [{ id: "openrouter", kind: "openrouter", url: "https://openrouter.ai/api/v1", name: "OpenRouter" }],
        models: [],
      },
    },
  },
}));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { parseReply, loggedSaid, VOICE_SYSTEM } = await import("./voice.svelte");

describe("Stage K: skills and lessons by voice", () => {
  it("names the skill a screen job follows", () => {
    expect(
      parseReply('{"do":"screen","goal":"order this week\'s list","skill":"Weekly order","say":"On it."}'),
    ).toEqual({
      do: "screen",
      goal: "order this week's list",
      skill: "Weekly order",
      say: "On it.",
    });
    // An empty skill is no skill.
    expect(parseReply('{"do":"screen","goal":"open mail","skill":" ","say":""}')).toEqual({
      do: "screen",
      goal: "open mail",
      say: "",
    });
    expect(loggedSaid({ do: "screen", goal: "g", say: "", skill: "S" })).toBe("screen job: g (skill: S)");
  });

  it("starts, notes, ends and drops a lesson", () => {
    expect(parseReply('{"do":"lesson","say":"Watching."}')).toEqual({ do: "lesson", say: "Watching." });
    expect(parseReply('{"do":"note"}')).toEqual({ do: "note" });
    expect(parseReply('{"do":"lesson_end","name":"Weekly report","say":"Got it."}')).toEqual({
      do: "lesson_end",
      name: "Weekly report",
      say: "Got it.",
    });
    expect(parseReply('{"do":"lesson_end","say":""}')).toEqual({ do: "lesson_end", name: "", say: "" });
    expect(parseReply('{"do":"lesson_cancel","say":"Dropped."}')).toEqual({ do: "lesson_cancel", say: "Dropped." });
  });

  it("tells the model about skills and lessons", () => {
    expect(VOICE_SYSTEM).toContain('"skill":"<its exact name>"');
    expect(VOICE_SYSTEM).toContain('{"do":"lesson"');
    expect(VOICE_SYSTEM).toContain('{"do":"note"}');
  });
});
