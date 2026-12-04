import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { callThisPc } = await import("$lib/remote");
const { voice, VOICE_SYSTEM } = await import("./voice.svelte");

/** The model's replies in turn; the prompts it was given are kept. */
function model(replies: string[]): string[] {
  const prompts: string[] = [];
  vi.mocked(callThisPc).mockImplementation((async (cmd: string, args: { prompt?: string }) => {
    if (cmd === "voice_answer") {
      prompts.push(args.prompt ?? "");
      return { raw: replies.shift() ?? "", spoken: false, firstWordsMs: 1, totalMs: 1 };
    }
    return cmd === "voice_see" ? { windows: [] } : [];
  }) as never);
  return prompts;
}

describe("go on after an answer that was said in full (Mac 2026-12-05)", () => {
  it("a yes to its offer to go on brings more on the subject, never 'I had finished'", async () => {
    voice.unsaid = "";
    const prompts = model([
      '{"do":"go_on"}',
      '{"do":"answer","say":"After that, the Quran was gathered into one book."}',
    ]);
    const r = await voice.respond("Yes", "");
    expect(r).toMatchObject({ do: "answer", say: "After that, the Quran was gathered into one book." });
    expect(prompts).toHaveLength(2);
    expect(prompts[1]).toContain("more on the same subject");
  });

  it("asked again and still nothing to carry on: it says so and invites a question", async () => {
    voice.unsaid = "";
    model(['{"do":"go_on"}', '{"do":"go_on"}']);
    const r = await voice.respond("Go on.", "");
    expect(r.do).toBe("answer");
    expect(r.do === "answer" && r.say).not.toBe("I had finished.");
  });

  it("cut off with words left: go on carries on with them, no second model call", async () => {
    voice.unsaid = "It was gathered into one book later.";
    const prompts = model(['{"do":"go_on"}']);
    const r = await voice.respond("Go on.", "");
    expect(r.do).toBe("go_on");
    expect(prompts).toHaveLength(1);
    voice.unsaid = "";
  });

  it("the model is told that go on with nothing unsaid means a new answer", () => {
    expect(VOICE_SYSTEM).toContain('With nothing "not said yet"');
  });
});
