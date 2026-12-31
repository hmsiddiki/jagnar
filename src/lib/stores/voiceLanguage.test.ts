import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { callThisPc } = await import("$lib/remote");
const { voice, parseReply, wrongLanguage, withoutIdentity, VOICE_SYSTEM } = await import("./voice.svelte");

beforeEach(() => {
  voice.status = {
    running: false,
    settings: { claude_review_model: "off", decide_here: false, speak_lang: "en" },
  } as never;
});

function model(replies: string[]): { prompts: string[]; languages: unknown[] } {
  const prompts: string[] = [];
  const languages: unknown[] = [];
  vi.mocked(callThisPc).mockImplementation((async (cmd: string, args: { prompt?: string; language?: string }) => {
    if (cmd === "voice_answer") {
      prompts.push(args.prompt ?? "");
      languages.push(args.language);
      return { raw: replies.shift() ?? "", spoken: false, firstWordsMs: 1, totalMs: 1 };
    }
    return cmd === "voice_see" ? { windows: [] } : [];
  }) as never);
  return { prompts, languages };
}

describe("answers in the user's speaking language (Zorin 2026-12-31)", () => {
  it("the reply names its language and a wrong one is seen", () => {
    expect(VOICE_SYSTEM).toContain('"lang":"..."');
    expect(wrongLanguage('{"do":"answer","lang":"Hindi","say":"Haan"}', "English")).toBe("Hindi");
    expect(wrongLanguage('{"do":"answer","lang":"english","say":"Yes"}', "English")).toBe("");
    expect(wrongLanguage('{"do":"answer","say":"Yes"}', "English")).toBe("");
  });

  it("a reply in Hindi to an English question is asked for once more, told the language", async () => {
    const { prompts, languages } = model([
      '{"do":"answer","lang":"Hindi","say":"Bangladesh mein dengue ki haalat kharab hai."}',
      '{"do":"answer","lang":"English","say":"Dengue cases in Bangladesh rose sharply."}',
    ]);
    const r = await voice.respond("Tell me about the dengue situation.", "");
    expect(r).toMatchObject({ do: "answer", say: "Dengue cases in Bangladesh rose sharply." });
    expect(prompts).toHaveLength(2);
    expect(prompts[1]).toContain("Your reply was in Hindi");
    expect(languages[0]).toBe("English");
  });
});

describe("no unasked 'I am Jagnar, made by the Jagnar Team' (Zorin 2026-12-31)", () => {
  const said = "I am Jagnar, made by the Jagnar Team, jagnar.com. Recent news includes dengue reports.";

  it("an opening saying who it is is left out unless the question was about that", () => {
    expect(withoutIdentity(said)).toBe("Recent news includes dengue reports.");
    expect(parseReply(JSON.stringify({ do: "answer", say: said }))).toMatchObject({
      say: "Recent news includes dengue reports.",
    });
    expect(parseReply(JSON.stringify({ do: "answer", me: true, say: said }))).toMatchObject({ say: said });
  });

  it("a reply that is only who it is stays, and other openings are untouched", () => {
    expect(withoutIdentity("I am Jagnar, made by the Jagnar Team.")).toBe("I am Jagnar, made by the Jagnar Team.");
    expect(withoutIdentity("It is sunny. Jagnar Team news later.")).toBe("It is sunny. Jagnar Team news later.");
  });
});
