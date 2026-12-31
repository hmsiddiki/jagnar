import { describe, expect, it, vi } from "vitest";

const call = vi.fn((..._a: unknown[]) => Promise.resolve());
vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: (...a: unknown[]) => call(...a), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { parseReply, toneOf, voice, VOICE_SYSTEM } = await import("./voice.svelte");

describe("M3: the tone an answer is said in", () => {
  it("keeps a known tone on an answer and a goodbye", () => {
    expect(parseReply('{"do":"answer","tone":"gentle","say":"That sounds hard."}')).toEqual({
      do: "answer",
      say: "That sounds hard.",
      tone: "gentle",
    });
    expect(parseReply('{"do":"end","tone":"Cheerful","say":"See you!"}')).toEqual({
      do: "end",
      say: "See you!",
      tone: "cheerful",
    });
  });

  it("drops an unknown or missing tone (said plain)", () => {
    expect(parseReply('{"do":"answer","tone":"sarcastic","say":"Sure."}')).toEqual({ do: "answer", say: "Sure." });
    expect(parseReply('{"do":"answer","say":"Sure."}')).toEqual({ do: "answer", say: "Sure." });
    expect(toneOf(3)).toBeUndefined();
    expect(toneOf(" calm ")).toBe("calm");
  });

  it("asks for the tone before the say, so a streamed answer knows it at its first sentence", () => {
    expect(VOICE_SYSTEM).toContain('{"do":"answer","tone":"...","lang":"...","say":"..."}');
    expect(VOICE_SYSTEM).toContain('always written before "say"');
  });

  it("passes the tone to This PC only when there is one", async () => {
    await voice.speak("Hello.", false, "1", "warm");
    expect(call).toHaveBeenLastCalledWith("voice_speak", { text: "Hello.", thenListen: false, id: "1", tone: "warm" });
    await voice.speak("Hello.", false, "2");
    expect(call).toHaveBeenLastCalledWith("voice_speak", { text: "Hello.", thenListen: false, id: "2" });
  });
});
