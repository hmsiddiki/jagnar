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

const { parseReply, screenReaderArgs, VOICE_SYSTEM } = await import("./voice.svelte");

describe("V3: jobs on the screen", () => {
  it("hands a task on the computer to the screen with its whole goal", () => {
    expect(
      parseReply('{"do":"screen","goal":"reply to the last email from Rahim: thanks, see you Monday","say":"On it."}'),
    ).toEqual({ do: "screen", goal: "reply to the last email from Rahim: thanks, see you Monday", say: "On it." });
    // No goal: nothing to do on the screen, so the words are said.
    expect(parseReply('{"do":"screen","goal":"","say":"Which email?"}')).toEqual({ do: "answer", say: "Which email?" });
  });

  it("tells the model never to refuse what a person could do on screen", () => {
    expect(VOICE_SYSTEM).toContain('{"do":"screen"');
    expect(VOICE_SYSTEM).toContain("Never say you cannot do something a person could do on screen");
  });

  it("asks the reader the user chose (Claude Code Sonnet unless set)", () => {
    expect(screenReaderArgs("")).toEqual({ via: "claude" });
    expect(screenReaderArgs("claude:opus")).toEqual({ via: "claude", model: "opus" });
    expect(screenReaderArgs("local:qwen2.5vl:7b")).toEqual({ via: "local", model: "qwen2.5vl:7b" });
    expect(screenReaderArgs("online:openrouter/google/gemini-2.5-flash")).toEqual({
      via: "online",
      model: "google/gemini-2.5-flash",
      endpoint: { id: "openrouter", kind: "openrouter", url: "https://openrouter.ai/api/v1" },
    });
    // A provider that is gone: no model, so the master says none was chosen.
    expect(screenReaderArgs("online:gone/x")).toEqual({ via: "online", model: "" });
  });
});
