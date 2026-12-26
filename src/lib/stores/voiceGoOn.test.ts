import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { callThisPc } = await import("$lib/remote");
const { voice, VOICE_SYSTEM, searchLine, yesNoOf, namesOf } = await import("./voice.svelte");

// One model talks and decides here (PLAN-VOICE-HANDS 39: the paid talker's reviewer is switched off).
beforeEach(() => {
  voice.status = { running: false, settings: { claude_review_model: "off", decide_here: false } } as never;
});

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

  it("more on its last answer never brings in the coding chat open on the screen (Windows 2026-12-26)", async () => {
    // After the Bangladesh news, "go on some more" was answered with a Qlopy core fix table from the coding chat.
    voice.unsaid = "";
    voice.lines = [
      { who: "you", text: "Tell me today's top news of Bangladesh.", at: 1 },
      { who: "jagnar", text: "Top stories include the dengue situation and the LNG crunch.", at: 2 },
    ];
    const prompts = model(['{"do":"go_on"}', '{"do":"answer","say":"Dengue cases rose again this week."}']);
    const chat = "agent: | 3 | Persist role changes across the Qlopy core |";
    await voice.respond("Okay, go on some more.", "", chat);
    expect(prompts).toHaveLength(2);
    expect(prompts[1]).not.toContain("Qlopy core");
    expect(prompts[1]).toContain("the LNG crunch");
    voice.lines = [];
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

describe("a question is waiting and the model hears go on (Windows 2026-12-21)", () => {
  it("the reply is judged on its own first, by meaning: a yes opens the browser search, no chat talk", async () => {
    voice.unsaid = "";
    voice.pending = {
      act: "open_url",
      target: "https://example.com/?q=news",
      question: "Shall I search in your browser?",
    };
    const prompts = model(['{"means":"yes"}']);
    const r = await voice.respond("Yes, go on.", "");
    expect(r).toEqual({ do: "confirm", yes: true });
    expect(prompts).toHaveLength(1);
    expect(prompts[0]).toContain("The question: Shall I search in your browser?");
    expect(prompts[0]).toContain("The user's reply: Yes, go on.");
    voice.pending = null;
  });

  it("a reply that is something else goes on to the full answer", async () => {
    voice.unsaid = "";
    voice.pending = {
      act: "open_url",
      target: "https://example.com/?q=news",
      question: "Shall I search in your browser?",
    };
    const prompts = model(['{"means":"other"}', '{"do":"answer","say":"It is seven o\'clock."}']);
    const r = await voice.respond("What time is it?", "");
    expect(r).toMatchObject({ do: "answer", say: "It is seven o'clock." });
    expect(prompts).toHaveLength(2);
    voice.pending = null;
  });

  it("a full-prompt go on while a question waits is asked again as its answer", async () => {
    voice.unsaid = "";
    voice.pending = {
      act: "open_url",
      target: "https://example.com/?q=news",
      question: "Shall I search in your browser?",
    };
    const prompts = model(["not json", '{"do":"go_on"}', '{"do":"confirm","yes":true}']);
    const r = await voice.respond("Yes, go on.", "");
    expect(r).toMatchObject({ do: "confirm", yes: true });
    expect(prompts[2]).toContain("their answer to it");
    voice.pending = null;
  });

  it("the model is told go on exists only when cut off, and a waiting question is answered first", () => {
    expect(VOICE_SYSTEM).toContain('Without "not said yet" below, never reply go_on');
    expect(VOICE_SYSTEM).toContain("their words are first of all their answer to it");
  });
});

describe("web search line", () => {
  it("is set up unless the user turned it off; then the browser is offered", () => {
    expect(searchLine(undefined)).toContain("Web search: set up");
    expect(searchLine("")).toContain("Web search: set up");
    expect(searchLine("brave")).toContain("Web search: set up");
    expect(searchLine("off")).toContain("search in the user's browser");
  });
});

describe("yes/no judge verdict", () => {
  it("reads yes, no and other; anything unreadable is not an answer", () => {
    expect(yesNoOf('{"means":"yes"}')).toBe(true);
    expect(yesNoOf(' {"means": "No"} ')).toBe(false);
    expect(yesNoOf('{"means":"other"}')).toBeNull();
    expect(yesNoOf("sure")).toBeNull();
  });
});

describe("names to listen for", () => {
  it("splits lines and commas, drops blanks and repeats", () => {
    expect(namesOf("Dhaka Post, Prothom Alo\n\n dhaka post \nRahim")).toEqual(["Dhaka Post", "Prothom Alo", "Rahim"]);
  });
});
