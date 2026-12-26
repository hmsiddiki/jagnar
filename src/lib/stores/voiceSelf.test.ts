import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { callThisPc } = await import("$lib/remote");
const { voice, selfBriefForVoice } = await import("./voice.svelte");

const ABOUT =
  "About this Jagnar (live, for you to know without searching):\n- You run on: Windows-PC.\n  - Mac-mini (macOS desktop, online)";

describe("the voice knows Jagnar itself (PLAN-SELF 1)", () => {
  it("the talker's prompt carries the core's About Jagnar block (owner 2026-12-27: the Mac was said out of reach)", async () => {
    const prompts: string[] = [];
    let asked = 0;
    vi.mocked(callThisPc).mockImplementation((async (cmd: string, args: Record<string, unknown>) => {
      if (cmd === "voice_self_brief") {
        asked++;
        return { text: ABOUT };
      }
      if (cmd === "voice_answer") {
        prompts.push(String(args.prompt ?? ""));
        return { raw: '{"do":"answer","say":"Mac-mini is online."}', spoken: false, firstWordsMs: 1, totalMs: 1 };
      }
      if (cmd === "voice_set") return { settings: {}, running: false };
      return cmd === "voice_see" ? { windows: [] } : [];
    }) as never);
    await voice.respond("what machines do I have", "");
    expect(prompts[0]).toContain("About Jagnar (the app you are part of):");
    expect(prompts[0]).toContain("Mac-mini (macOS desktop, online)");
    // Asked once a minute, not on every turn.
    await voice.respond("and is the mac on", "");
    expect(prompts[1]).toContain("Mac-mini (macOS desktop, online)");
    expect(asked).toBe(1);
  });

  it("no text, no block", () => {
    expect(selfBriefForVoice("")).toBe("");
    expect(selfBriefForVoice(null)).toBe("");
    expect(selfBriefForVoice(" x ")).toBe("\nAbout Jagnar (the app you are part of):\nx");
  });
});
