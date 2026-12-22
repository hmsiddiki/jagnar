import { beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
const callThisPc = vi.fn();
const freeDecide = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke }));
vi.mock("$lib/remote", () => ({ callThisPc, onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { voice } = await import("./voice.svelte");
const { thinForVoice, summaryOf, summaryChain, SUMMARY_MAX, SUMMARY_ORDER } = await import("$lib/voiceThin");

const RAW = ["Name: Neel", "Uses Vivaldi: opens sites in Vivaldi"];
const thin = (over: Record<string, unknown> = {}) => ({
  summary: "",
  stale: false,
  fp: "fp1",
  lines: [] as string[],
  regular: [] as string[],
  ...over,
});
const status = (values: Record<string, unknown> = {}) =>
  ({
    running: true,
    settings: { on: true, speak_lang: "en", listen_lang: "en", decide_here: false, log: false, ...values },
  }) as never;

describe("the voice's thin layer (PLAN-VOICE-HANDS 22)", () => {
  beforeEach(() => {
    invoke.mockReset();
    callThisPc.mockReset();
    freeDecide.mockReset();
  });

  it("the summary goes in place of the raw lines; the raw lines only until a summary exists", () => {
    const withSummary = thinForVoice(
      thin({ summary: "Neel opens sites in Vivaldi.", regular: ["Project Jagnar (~/jagnar): 9 chats lately"] }),
    );
    expect(withSummary).toContain("About the user (a summary of their memory):\nNeel opens sites in Vivaldi.");
    expect(withSummary).toContain("The user's regular things (worked out from what they do lately):\n- Project Jagnar");
    expect(withSummary).not.toContain("- Name: Neel");
    const before = thinForVoice(thin({ stale: true, lines: RAW }));
    expect(before).toContain("About the user (their memory):\n- Name: Neel\n- Uses Vivaldi");
    expect(thinForVoice(thin())).toBe("");
    expect(thinForVoice(null)).toBe("");
  });

  it("a model's summary is cleaned and cut to the fixed size at a word", () => {
    expect(summaryOf('```\nSummary: "Neel likes  short answers."\n```')).toBe("Neel likes short answers.");
    expect(summaryOf("<think>hmm</think>Uses Vivaldi.")).toBe("Uses Vivaldi.");
    const long = summaryOf("Likes short answers and plain words. ".repeat(40));
    expect(long.length).toBeLessThanOrEqual(SUMMARY_MAX);
    expect(long.endsWith("…")).toBe(true);
  });

  it("the summary is made on free and local models first, the paid agent last", () => {
    expect(SUMMARY_ORDER.at(-1)).toBe("claude");
    const all = { gemini: true, cloudflare: true, free: true, local: true, nemotron: true, claude: true };
    expect(summaryChain(all)).toEqual(["gemini", "cloudflare", "free", "local", "nemotron", "claude"]);
    expect(summaryChain({ ...all, gemini: false, cloudflare: false, nemotron: false })).toEqual([
      "free",
      "local",
      "claude",
    ]);
  });

  it("every turn carries the summary and the regular things, not the raw About me lines", async () => {
    voice.status = status({ thinker: "free" });
    freeDecide.mockResolvedValue({ by: "x", text: '{"do":"answer","say":"Hi."}' });
    callThisPc.mockImplementation(async (cmd: string) => {
      if (cmd === "voice_thin")
        return thin({
          summary: "Neel opens sites in Vivaldi and likes short answers.",
          regular: ["Project Jagnar (~/jagnar): 9 chats lately", "Reminder today 17:00: Call the bank"],
        });
      // The old raw lines: never asked for in a turn any more.
      if (cmd === "voice_about_me") return { fp: "fp1", lines: RAW };
      return null;
    });
    expect(await voice.respond("hello", "")).toMatchObject({ say: "Hi." });
    const prompt = String(freeDecide.mock.calls[0][1]);
    expect(prompt).toContain("Neel opens sites in Vivaldi and likes short answers.");
    expect(prompt).toContain("- Reminder today 17:00: Call the bank");
    expect(prompt).toContain("- Project Jagnar (~/jagnar): 9 chats lately");
    expect(prompt).not.toContain("Name: Neel");
    expect(callThisPc.mock.calls.some((c) => c[0] === "voice_about_me")).toBe(false);
  });

  it("About me unchanged: no summary is made, no model asked", async () => {
    voice.have = { nvidiaKey: false, claude: true, models: [] } as never;
    callThisPc.mockImplementation(async (cmd: string) =>
      cmd === "voice_thin" ? thin({ summary: "Kept.", stale: false }) : null,
    );
    expect(await voice.summarise()).toBe(false);
    expect(callThisPc.mock.calls.some((c) => c[0] === "voice_answer" || c[0] === "voice_about_me_summary")).toBe(false);
  });

  it("About me changed: a quiet summary is made in the background, free first, and kept with its fingerprint", async () => {
    voice.status = status();
    voice.have = {
      nvidiaKey: false,
      claude: true,
      models: [],
      cloudflareUrl: "https://api.cloudflare.com/client/v4/accounts/acc1/ai/v1",
    } as never;
    let saved = false;
    callThisPc.mockImplementation(async (cmd: string, a: { via?: string; summary?: string }) => {
      if (cmd === "voice_thin")
        return saved ? thin({ summary: "Neel uses Vivaldi." }) : thin({ stale: true, lines: RAW, fp: "fp2" });
      if (cmd === "voice_about_me") return { fp: "fp2", lines: RAW };
      if (cmd === "voice_answer" && a.via === "setup") throw new Error("Workers AI: 429");
      if (cmd === "voice_answer") return { raw: "Neel uses Vivaldi.", spoken: false };
      if (cmd === "voice_about_me_summary") {
        saved = true;
        return { summary: a.summary };
      }
      return null;
    });
    expect(await voice.summarise()).toBe(true);
    const answers = callThisPc.mock.calls.filter((c) => c[0] === "voice_answer");
    // Cloudflare free first (it failed), then the paid agent; both quiet, nothing spoken.
    expect(answers.map((c) => c[1].via ?? "warm")).toEqual(["setup", "warm"]);
    expect(answers.every((c) => c[1].quiet === true && c[1].thenListen === false)).toBe(true);
    expect(String(answers[0][1].prompt)).toContain("- Uses Vivaldi: opens sites in Vivaldi");
    const kept = callThisPc.mock.calls.find((c) => c[0] === "voice_about_me_summary");
    expect(kept![1]).toEqual({ summary: "Neel uses Vivaldi.", fp: "fp2" });
    expect(callThisPc.mock.calls.some((c) => c[0] === "voice_speak")).toBe(false);
    // The next turn gets the new summary at once.
    expect(await voice.aboutMe()).toContain("Neel uses Vivaldi.");
  });
});
