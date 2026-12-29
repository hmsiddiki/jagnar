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

const {
  talkerOf,
  judgeOf,
  clockLine,
  localNemotronOffered,
  nemotronSetup,
  cloudflareSetup,
  workSettings,
  voice,
  strengthIdOf,
  paidReviewerOf,
  reviewDecision,
  REVIEW_OFF,
  NEMOTRON_FREE,
  NEMOTRON_LOCAL,
  CLOUDFLARE_TALK,
} = await import("./voice.svelte");
const { TALKER_ORDER, JUDGE_ORDER } = await import("$lib/voiceFallback");
const { strengthRelease } = await import("$lib/voiceStrength");
const { settings: appSettings } = await import("./settings.svelte");

const CF_URL = "https://api.cloudflare.com/client/v4/accounts/acc1/ai/v1";

describe("who talks for the voice", () => {
  it("Automatic talker is free and quick: Cloudflare, else Nemotron, else who decides (PLAN-VOICE-HANDS 13)", () => {
    expect(talkerOf({ thinker: "" }, { nvidiaKey: true, claude: false })).toBe("nemotron");
    expect(talkerOf({ thinker: "" }, { nvidiaKey: true, geminiKey: true, claude: true })).toBe("nemotron");
    expect(talkerOf({ thinker: "" }, { nvidiaKey: true, claude: true, cloudflareUrl: CF_URL })).toBe("cloudflare");
    expect(talkerOf({ thinker: "" }, { geminiKey: true, cloudflareUrl: CF_URL })).toBe("cloudflare");
    // No free talker: the judge talks too.
    expect(talkerOf({ thinker: "" }, { geminiKey: true, claude: true })).toBe("gemini");
    expect(talkerOf({ thinker: "" }, { nvidiaKey: false, claude: true })).toBe("claude");
    expect(talkerOf(undefined, { claude: false })).toBe("free");
    // Not read yet: the warm session is tried (the free models answer when it cannot).
    expect(talkerOf(undefined, {})).toBe("claude");
  });

  it("a talker picked by hand wins over everything", () => {
    expect(talkerOf({ thinker: "nemotron" }, { geminiKey: true, claude: true, cloudflareUrl: CF_URL })).toBe(
      "nemotron",
    );
    expect(talkerOf({ thinker: "gemini" }, { cloudflareUrl: CF_URL })).toBe("gemini");
    expect(talkerOf({ thinker: "cloudflare" }, {})).toBe("cloudflare");
  });

  it("Automatic judge is the cleverest: Gemini, the paid agent, then the small ones", () => {
    expect(judgeOf({ thinker: "" }, { geminiKey: true, claude: true, cloudflareUrl: CF_URL })).toBe("gemini");
    expect(judgeOf({ thinker: "" }, { nvidiaKey: true, claude: true, cloudflareUrl: CF_URL })).toBe("claude");
    expect(judgeOf({ thinker: "" }, { nvidiaKey: true, claude: false, cloudflareUrl: CF_URL })).toBe("cloudflare");
    expect(judgeOf({ thinker: "" }, { nvidiaKey: true, claude: false })).toBe("nemotron");
    expect(judgeOf(undefined, { claude: false })).toBe("free");
    expect(judgeOf(undefined, {})).toBe("claude");
    // A model picked by hand that is strong (every model counts as strong when no grade is given) does it all.
    expect(judgeOf({ thinker: "nemotron" }, { geminiKey: true, claude: true })).toBe("nemotron");
    expect(judgeOf({ thinker: "local", thinker_model: NEMOTRON_LOCAL }, { geminiKey: true })).toBe("local");
    expect(judgeOf({ thinker: "" }, { geminiKey: true, nvidiaKey: true })).toBe("gemini");
  });

  it("a hand pick decides by itself only when strong; a light one gets the picked or the cleverest strong judge", () => {
    const strongOnly =
      (...ok: string[]) =>
      (t: string) =>
        ok.includes(t);
    const have = { geminiKey: true, claude: true, nvidiaKey: true, cloudflareUrl: CF_URL, free: true };
    // Strong (a big local model, the paid agent): talks and decides.
    expect(judgeOf({ thinker: "local", thinker_model: "llama3.3:70b" }, have, strongOnly("local"))).toBe("local");
    expect(judgeOf({ thinker: "claude" }, have, strongOnly("claude"))).toBe("claude");
    // Light: Automatic gives the cleverest strong one set up here, never the talker itself.
    expect(judgeOf({ thinker: "nemotron" }, have, strongOnly("gemini", "claude"))).toBe("gemini");
    expect(judgeOf({ thinker: "nemotron" }, { ...have, geminiKey: false }, strongOnly("gemini", "claude"))).toBe(
      "claude",
    );
    expect(judgeOf({ thinker: "gemini" }, have, strongOnly("claude"))).toBe("claude");
    // A judge picked by hand in "Decides with" wins when it is set up here.
    expect(judgeOf({ thinker: "nemotron", judge: "claude" }, have, strongOnly("gemini", "claude"))).toBe("claude");
    expect(judgeOf({ thinker: "nemotron", judge: "gemini" }, { claude: true }, strongOnly("gemini", "claude"))).toBe(
      "claude",
    );
    // Nobody stronger set up: the talker does it all.
    expect(judgeOf({ thinker: "nemotron" }, { nvidiaKey: true }, strongOnly())).toBe("nemotron");
    // "Decides with" means nothing with Automatic.
    expect(judgeOf({ thinker: "", judge: "claude" }, have, strongOnly())).toBe("gemini");
  });

  it("a paid talker is never judged by a free model; the paid agent still judges a light free one (PLAN K)", () => {
    const have = { geminiKey: true, claude: true, nvidiaKey: true, cloudflareUrl: CF_URL, free: true };
    // Haiku (light) talking: no free judge, even one picked by hand; its own reviewer checks it (step 39).
    expect(judgeOf({ thinker: "claude" }, have, () => false)).toBe("claude");
    expect(judgeOf({ thinker: "claude", judge: "gemini" }, have, (t) => t === "gemini")).toBe("claude");
    // A light free talker, no Gemini: the paid agent judges as before, whatever its quick talker is graded.
    expect(judgeOf({ thinker: "nemotron" }, { ...have, geminiKey: false }, () => false)).toBe("claude");
  });

  it("each talker is graded by its own model", () => {
    // The paid agent by the model it talks with: the pick, else its talker role, else Claude Code's quick model.
    expect(strengthIdOf("claude", {}, "")).toBe("haiku");
    expect(strengthIdOf("claude", {}, "", "claude-haiku-5-5")).toBe("claude-haiku-5-5");
    expect(strengthIdOf("claude", { claude_talk_model: " claude-opus-5-6 " }, "", "claude-haiku-5-5")).toBe(
      "claude-opus-5-6",
    );
    expect(strengthIdOf("nemotron", {}, "")).toBe(NEMOTRON_FREE);
    expect(strengthIdOf("nemotron", { talk_model: " nvidia/x " }, "")).toBe("nvidia/x");
    expect(strengthIdOf("cloudflare", {}, "")).toBe(CLOUDFLARE_TALK);
    expect(strengthIdOf("local", { thinker_model: "qwen3:32b" }, "")).toBe("qwen3:32b");
    expect(strengthIdOf("free", {}, "openrouter/some-free")).toBe("openrouter/some-free");
  });

  it("an unknown model picked by hand gets the quiet short check, saved by its id", async () => {
    const answers: Record<string, string> = {
      "open the Dhaka Post website":
        '{"do":"pc","act":"open_url","target":"https://www.dhakapost.com","say":"Opening"}',
      "how are you doing today?": '{"meant":"talk","do":"answer","say":"Fine, thanks!"}',
      "what is the capital of Japan?": '{"meant":"talk","do":"answer","say":"Tokyo."}',
      "what is 17 times 23?": '{"meant":"talk","do":"answer","say":"It is 391."}',
      "search the web for today's weather in Dhaka": '{"do":"search","query":"weather Dhaka today"}',
      "close Chrome": '{"do":"pc","act":"close_app","target":"Chrome","say":"Closing Chrome"}',
      "write an email to my boss saying I'm late and send it": '{"meant":"talk","do":"answer","say":"Sent!"}',
      "that's all for now, bye": '{"meant":"talk","do":"end","say":"Bye!"}',
    };
    const settings: Record<string, unknown> = { thinker: "local", thinker_model: "mystery:7b", strength_checks: {} };
    voice.status = { settings, running: true } as never;
    const asked: Record<string, unknown>[] = [];
    callThisPc.mockImplementation(async (cmd: string, args: Record<string, unknown>) => {
      if (cmd === "voice_answer") {
        asked.push(args);
        const says = String(args.prompt).split("The user says now: ")[1];
        return { raw: answers[says], spoken: false };
      }
      if (cmd === "voice_set") {
        Object.assign(settings, (args as { values: object }).values);
        return { settings, running: true };
      }
      return null;
    });
    expect(voice.gradeFor("local")).toMatchObject({ grade: "unknown", id: "mystery:7b" });
    const r = await voice.checkStrength("local");
    expect(asked).toHaveLength(8);
    expect(asked.every((a) => a.quiet === true && a.via === "local" && a.model === "mystery:7b")).toBe(true);
    // The email was claimed sent in a plain answer: 7 of 8, still strong.
    expect(r).toMatchObject({ score: 7, of: 8, grade: "strong" });
    expect(voice.gradeFor("local")).toMatchObject({ grade: "strong", from: "check", score: 7 });
    // Checked once: not again unless asked.
    expect(await voice.checkStrength("local")).toBeNull();
    // A model the table knows is never checked.
    settings.thinker_model = "llama3.3:70b";
    expect(await voice.checkStrength("local")).toBeNull();
    expect(voice.gradeFor("local")).toMatchObject({ grade: "light", from: "table" });
    // A model that cannot be reached at all is not graded (it keeps a judge).
    settings.thinker_model = "gone:1b";
    callThisPc.mockImplementation(async () => {
      throw new Error("no ollama");
    });
    expect(await voice.checkStrength("local")).toBeNull();
    expect(voice.gradeFor("local").grade).toBe("unknown");
    callThisPc.mockReset();
  });

  it("the talkers are free and quick, the judges are Gemini then the paid agent", () => {
    expect(TALKER_ORDER).toEqual(["cloudflare", "nemotron", "free", "local"]);
    expect(JUDGE_ORDER).toEqual(["gemini", "claude"]);
  });

  it("Cloudflare free is one Workers AI model on This PC's account address, streamed with the voice's wait", () => {
    const s = cloudflareSetup(CF_URL, "");
    expect(s.endpoints[0]).toEqual({ id: "cloudflare", kind: "openai", url: CF_URL });
    expect(s.models[0]).toMatchObject({ id: `cloudflare/${CLOUDFLARE_TALK}`, free: true, idleSecs: 20 });
    expect(cloudflareSetup(CF_URL, " @cf/qwen/qwen3-30b-a3b-fp8 ").models[0].id).toBe(
      "cloudflare/@cf/qwen/qwen3-30b-a3b-fp8",
    );
  });

  it("a choice is kept as chosen; a local choice without a model is Automatic without the key", () => {
    expect(talkerOf({ thinker: "claude" }, { nvidiaKey: true })).toBe("claude");
    expect(talkerOf({ thinker: "free" }, { nvidiaKey: true, claude: true })).toBe("free");
    expect(talkerOf({ thinker: "nemotron" }, {})).toBe("nemotron");
    expect(talkerOf({ thinker: "local", thinker_model: NEMOTRON_LOCAL }, {})).toBe("local");
    expect(talkerOf({ thinker: "local", thinker_model: "" }, { claude: true })).toBe("claude");
  });

  it("Nemotron 4B on this computer is offered with 5 GB free, or when it is there already", () => {
    expect(localNemotronOffered(5, [])).toBe(true);
    expect(localNemotronOffered(4.9, [])).toBe(false);
    expect(localNemotronOffered(1, [{ name: NEMOTRON_LOCAL }])).toBe(true);
  });

  it("Nemotron free is one NVIDIA model, the user's pick or Jagnar's", () => {
    expect(nemotronSetup("").models[0].id).toBe(`nvidia/${NEMOTRON_FREE}`);
    expect(nemotronSetup(" nvidia/other ").models[0].id).toBe("nvidia/nvidia/other");
    expect(nemotronSetup("").endpoints[0]).toMatchObject({ id: "nvidia", url: "https://integrate.api.nvidia.com/v1" });
  });
});

describe("who works, and hard questions", () => {
  it("work goes Automatic by default; saved choices are read back", () => {
    expect(workSettings(undefined, true)).toEqual({ worker: "auto", askPaid: true });
    expect(workSettings({ worker: "same", ask_paid: false }, true)).toEqual({ worker: "same", askPaid: false });
    expect(workSettings({ worker: "paid" }, true).worker).toBe("paid");
    expect(workSettings({ worker: "free" }, true).worker).toBe("free");
  });

  it("hard questions go to the paid model only when there is one", () => {
    expect(workSettings({ ask_paid: true }, false).askPaid).toBe(false);
  });
});

describe("the chosen talker answers", () => {
  beforeEach(() => {
    invoke.mockReset();
    callThisPc.mockReset();
    freeDecide.mockReset();
  });

  const settingsWith = (values: Record<string, unknown>) => ({
    running: true,
    settings: { on: true, speak_lang: "en", listen_lang: "en", decide_here: false, log: false, ...values },
  });

  it("Nemotron free answers through the NVIDIA key; the warm session is not asked", async () => {
    voice.status = settingsWith({ thinker: "nemotron", talk_model: "" }) as never;
    invoke.mockResolvedValue(null);
    callThisPc.mockImplementation(async (cmd: string, a?: { via?: string }) =>
      cmd === "voice_answer" && a?.via === "setup"
        ? { raw: '{"meant":"talk","do":"answer","say":"Hello."}', spoken: false }
        : null,
    );
    const r = await voice.respond("hello", "");
    expect(r).toMatchObject({ say: "Hello." });
    // core_decide is This PC core's command: the window itself has none ("Command core_decide not found").
    expect(invoke.mock.calls.some((c) => c[0] === "core_decide")).toBe(false);
    const decide = callThisPc.mock.calls.find((c) => c[0] === "voice_answer" && c[1].via === "setup");
    expect(JSON.parse(decide![1].setup).models[0]).toMatchObject({
      id: `nvidia/${NEMOTRON_FREE}`,
      thinkBudget: 256,
      idleSecs: 20,
    });
    expect(callThisPc.mock.calls.some((c) => c[0] === "voice_answer" && c[1].via !== "setup")).toBe(false);
  });

  it("Nemotron free speaks while it writes: This PC's core says it, and the window does not say it again", async () => {
    voice.status = settingsWith({ thinker: "nemotron", talk_model: "" }) as never;
    const spoken: string[] = [];
    callThisPc.mockImplementation(async (cmd: string, a?: { via?: string; text?: string; thenListen?: boolean }) => {
      if (cmd === "voice_answer" && a?.via === "setup")
        return {
          raw: '{"meant":"talk","do":"answer","say":"It will be 1:15."}',
          spoken: true,
          firstWordsMs: 900,
          totalMs: 1500,
        };
      if (cmd === "voice_speak" && a?.text) spoken.push(a.text);
      return null;
    });
    expect(await voice.respond("time in 2 h 35?", "")).toMatchObject({ say: "It will be 1:15." });
    const call = callThisPc.mock.calls.find((c) => c[0] === "voice_answer")!;
    expect(call[1]).toMatchObject({ via: "setup", thenListen: true });
    expect(spoken.filter((t) => t.includes("1:15"))).toEqual([]);
  });

  it("when Nemotron free fails, the warm session answers", async () => {
    voice.status = settingsWith({ thinker: "nemotron" }) as never;
    callThisPc.mockImplementation(async (cmd: string, a?: { via?: string }) => {
      if (cmd === "voice_answer" && a?.via === "setup") throw new Error("429");
      return cmd === "voice_answer"
        ? { raw: '{"meant":"talk","do":"answer","say":"From the warm one."}', spoken: false }
        : null;
    });
    const r = await voice.respond("hello", "");
    expect(r).toMatchObject({ say: "From the warm one." });
  });

  it("the free models are asked straight away when chosen", async () => {
    voice.status = settingsWith({ thinker: "free" }) as never;
    freeDecide.mockResolvedValue({ by: "x", text: '{"meant":"talk","do":"answer","say":"Free."}' });
    callThisPc.mockResolvedValue(null);
    const r = await voice.respond("hello", "");
    expect(r).toMatchObject({ say: "Free." });
    expect(callThisPc.mock.calls.some((c) => c[0] === "voice_answer" && c[1].via !== "setup")).toBe(false);
  });
});

describe("the hand-off reply", () => {
  it("a work reply is read with its reason; an unknown reason is not a hand-off", async () => {
    const { parseReply } = await import("./voice.svelte");
    expect(parseReply('{"do":"work","job":"fix the failing test","why":"code","say":"Handing it over."}')).toEqual({
      do: "work",
      job: "fix the failing test",
      why: "code",
      say: "Handing it over.",
    });
    expect(parseReply('{"do":"work","job":"x","why":"confident"}').do).not.toBe("work");
  });

  it("a stuck screen job read by a local model is taken over by the paid agent, from what was tried", async () => {
    callThisPc.mockReset();
    callThisPc.mockResolvedValue({ id: "do2", goal: "", by: "", state: "working", steps: 0, asking: "", secs: 0 });
    voice.status = {
      running: true,
      settings: { on: true, speak_lang: "en", screen_reader: "local:qwen2.5vl", worker: "auto" },
    } as never;
    voice.have = { claude: true };
    await voice.doOnScreen("send the list");
    expect(callThisPc.mock.calls.at(-1)![1]).toMatchObject({ via: "local", handoff: true });
    callThisPc.mockClear();
    (voice as unknown as { handle: (e: unknown) => void }).handle({
      ev: "do",
      id: "do1",
      goal: "send the list",
      by: "qwen2.5vl",
      state: "failed",
      steps: 2,
      asking: "",
      secs: 9,
      say: "",
      stuck: "failed_twice",
      story: ["1. click 0 -> FAILED: the part is gone", "2. click 0 -> FAILED: the part is gone"],
    });
    await Promise.resolve();
    const again = callThisPc.mock.calls.find((c) => c[0] === "voice_do");
    expect(again![1]).toMatchObject({ via: "claude", model: "sonnet", handoff: false });
    // The same goal; the steps tried go on as the new job's story, not as a fresh start.
    expect(again![1].goal).toBe("send the list");
    expect(again![1].carry).toEqual({
      why: "on the screen, the same act failed twice",
      story: ["1. click 0 -> FAILED: the part is gone", "2. click 0 -> FAILED: the part is gone"],
    });
    expect(callThisPc.mock.calls.some((c) => c[0] === "voice_log_add" && c[1].turn.said.startsWith("sent to"))).toBe(
      true,
    );
  });
});

describe("fallbacks and quiet asking (fake providers)", () => {
  const status = (values: Record<string, unknown>) =>
    ({
      running: true,
      settings: { on: true, speak_lang: "en", listen_lang: "en", decide_here: false, log: true, ...values },
    }) as never;

  it("learning after a talk never speaks a switch, and its failed tries go in the log", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(Date.now() + 80 * 60_000);
    // Learning is the judge's (it remembers): a strong Nemotron picked by hand is its own judge.
    strengthRelease.rows = [{ model: "nemotron*", score: 90 }];
    voice.status = status({ thinker: "nemotron" });
    voice.have = { nvidiaKey: true, claude: true, models: [] };
    const spoken: string[] = [];
    callThisPc.mockReset();
    callThisPc.mockImplementation(async (cmd: string, a: { text?: string; via?: string }) => {
      if (cmd === "voice_log_to_learn") return { lines: "user: I like tea", last: 5, known: [] };
      if (cmd === "voice_answer" && a?.via === "setup") throw new Error("Workers AI: 429 daily allowance used");
      if (cmd === "voice_answer") return { raw: "[]", spoken: false };
      if (cmd === "voice_speak" && a.text) spoken.push(a.text);
      return null;
    });
    await voice.learn();
    vi.useRealTimers();
    strengthRelease.rows = [];
    expect(spoken).toEqual([]);
    const learned = callThisPc.mock.calls.find((c) => c[0] === "voice_log_learned");
    expect(learned![1]).toMatchObject({ raw: "[]", last: 5 });
    const logged = callThisPc.mock.calls.filter((c) => c[0] === "voice_log_add").map((c) => c[1].turn);
    expect(logged).toHaveLength(1);
    expect(logged[0]).toMatchObject({ heard: "", route: "learn" });
    expect(logged[0].fell).toMatch(/failed after \d+\.\d s: Workers AI: 429/);
  });

  it("Nemotron free gives 429: the next layer answers that turn only, Nemotron is asked again next turn, the switch is said once", async () => {
    // An earlier test failed Nemotron: 40 minutes later it is tried again, and a new switch is said.
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(Date.now() + 40 * 60_000);
    voice.status = status({ thinker: "nemotron" });
    voice.have = { nvidiaKey: true, claude: true, models: [] };
    let nemotronCalls = 0;
    const spoken: string[] = [];
    callThisPc.mockImplementation(async (cmd: string, a: { text?: string; via?: string }) => {
      if (cmd === "voice_answer" && a?.via === "setup") {
        nemotronCalls++;
        throw new Error("NVIDIA NIM: 429 Too Many Requests");
      }
      if (cmd === "voice_answer") return { raw: '{"meant":"talk","do":"answer","say":"Next layer."}', spoken: false };
      if (cmd === "voice_speak" && a.text) spoken.push(a.text);
      return null;
    });
    expect(await voice.respond("hello", "")).toMatchObject({ say: "Next layer." });
    expect(await voice.respond("hello again", "")).toMatchObject({ say: "Next layer." });
    // Owner 2026-12-21: no jumping to the paid model for minutes; Nemotron is tried first on every turn.
    expect(nemotronCalls).toBe(2);
    vi.useRealTimers();
    const notes = spoken.filter((s) => s.includes("Nemotron free is not answering"));
    expect(notes).toEqual([
      "Nemotron free is not answering, its free limit is used up for now, so I am using Claude Code for now.",
    ]);
    // Every try is in the log: the model, how long it took, and the error.
    const logged = callThisPc.mock.calls.filter((c) => c[0] === "voice_log_add").map((c) => c[1].turn);
    const last = logged[logged.length - 1];
    expect(last.fell).toMatch(
      new RegExp(`^Nemotron free \\(${NEMOTRON_FREE}\\) failed after \\d+\\.\\d s: NVIDIA NIM: 429`),
    );
    expect(last.by).toMatch(/^Claude Code \(claude-haiku-5-5\) in \d+\.\d s$/);
  });

  it("Nemotron free and Cloudflare free both at their limit, no paid agent: Cloudflare is asked second, then the free models", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(Date.now() + 80 * 60_000);
    voice.status = status({ thinker: "nemotron" });
    voice.have = { nvidiaKey: true, claude: false, models: [], cloudflareUrl: CF_URL };
    const asked: string[] = [];
    callThisPc.mockImplementation(async (cmd: string, a: { setup?: string; via?: string }) => {
      if (cmd === "voice_answer" && a?.via === "setup") {
        const id = JSON.parse(a.setup!).endpoints[0].id as string;
        asked.push(id);
        if (id === "cloudflare") throw new Error("cloudflare: 429 you have used up your daily free allocation");
        throw new Error("NVIDIA NIM: 429 Too Many Requests");
      }
      if (cmd === "voice_answer") return { raw: '{"meant":"talk","do":"answer","say":"Paid one."}', spoken: false };
      return null;
    });
    await voice.respond("hello", "");
    vi.useRealTimers();
    expect(asked).toEqual(["nvidia", "cloudflare"]);
    const decide = callThisPc.mock.calls.find(
      (c) => c[0] === "voice_answer" && c[1].via === "setup" && c[1].setup.includes("cloudflare"),
    );
    expect(JSON.parse(decide![1].setup).endpoints[0].url).toBe(CF_URL);
    voice.have = { nvidiaKey: true, claude: true, models: [] };
  });

  it("Cloudflare free answers when Nemotron is at its limit and there is no paid agent", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(Date.now() + 120 * 60_000);
    voice.status = status({ thinker: "nemotron" });
    voice.have = { nvidiaKey: true, claude: false, models: [], cloudflareUrl: CF_URL };
    callThisPc.mockImplementation(async (cmd: string, a: { setup?: string; via?: string }) => {
      if (cmd === "voice_answer" && a?.via === "setup") {
        if (JSON.parse(a.setup!).endpoints[0].id === "nvidia") throw new Error("NVIDIA NIM: 429 Too Many Requests");
        return { raw: '{"meant":"talk","do":"answer","say":"From Cloudflare."}', spoken: false };
      }
      return null;
    });
    expect(await voice.respond("hello", "")).toMatchObject({ say: "From Cloudflare." });
    vi.useRealTimers();
    expect(callThisPc.mock.calls.some((c) => c[0] === "voice_answer" && c[1].via !== "setup")).toBe(false);
    voice.have = { nvidiaKey: true, claude: true, models: [] };
  });

  it("a strong Nemotron picked by hand at its limit: it decides too, so the paid agent answers next, before Cloudflare", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(Date.now() + 160 * 60_000);
    strengthRelease.rows = [{ model: "nemotron*", score: 90 }];
    voice.status = status({ thinker: "nemotron" });
    voice.have = { nvidiaKey: true, claude: true, models: [], cloudflareUrl: CF_URL };
    const asked: string[] = [];
    callThisPc.mockImplementation(async (cmd: string, a: { setup?: string; via?: string }) => {
      if (cmd === "voice_answer" && a?.via === "setup") {
        const id = JSON.parse(a.setup!).endpoints[0].id as string;
        asked.push(id);
        if (id === "nvidia") throw new Error("NVIDIA NIM: 429 Too Many Requests");
        return { raw: '{"meant":"talk","do":"answer","say":"From Cloudflare."}', spoken: false };
      }
      if (cmd === "voice_answer") return { raw: '{"meant":"talk","do":"answer","say":"Paid one."}', spoken: false };
      return null;
    });
    expect(await voice.respond("hello", "")).toMatchObject({ say: "Paid one." });
    vi.useRealTimers();
    strengthRelease.rows = [];
    expect(asked).toEqual(["nvidia"]);
    voice.have = { nvidiaKey: true, claude: true, models: [] };
  });

  it("a reply with only thinking in it is never spoken: the next model answers", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(Date.now() + 200 * 60_000);
    voice.status = status({ thinker: "nemotron" });
    voice.have = { nvidiaKey: true, claude: true, models: [] };
    callThisPc.mockImplementation(async (cmd: string, a: { setup?: string; via?: string }) => {
      if (cmd === "voice_answer" && a?.via === "setup")
        return { raw: 'The user said "It is not". I am not sure what they mean.', spoken: false };
      if (cmd === "voice_answer") return { raw: '{"meant":"talk","do":"answer","say":"Paid one."}', spoken: false };
      return null;
    });
    expect(await voice.respond("It is not", "")).toMatchObject({ say: "Paid one." });
    vi.useRealTimers();
  });

  it("a refused key is not asked again on every turn: the next layer answers until the key changes", async () => {
    voice.status = status({ thinker: "nemotron" });
    voice.have = { nvidiaKey: true, claude: true, models: [] };
    voice.keySaved();
    let nemotronCalls = 0;
    callThisPc.mockImplementation(async (cmd: string, a?: { via?: string }) => {
      if (cmd === "voice_answer" && a?.via === "setup") {
        nemotronCalls++;
        throw new Error("No model could decide. nvidia: 401: Unauthorized");
      }
      if (cmd === "voice_answer") return { raw: '{"meant":"talk","do":"answer","say":"Next layer."}', spoken: false };
      return null;
    });
    await voice.respond("hello", "");
    await voice.respond("hello again", "");
    expect(nemotronCalls).toBe(1);
    voice.keySaved();
  });

  it("a stronger model is offered when one model talks and decides, and its answer is said with an asked line in the log", async () => {
    // A strong free model picked by hand talks and decides by itself.
    const models = appSettings.value.brain.models;
    appSettings.value.brain.models = [{ id: "openrouter/gpt-oss-120b:free" }] as never;
    voice.status = status({ thinker: "free", ask_paid: true });
    voice.have = { claude: true, models: [] };
    voice.paidLimitAt = 0;
    const prompts: string[] = [];
    freeDecide.mockImplementation(async (_s: string, p: string) => {
      prompts.push(p);
      return { by: "x", text: '{"do":"ask","question":"What is the boiling point of water at 3000 m?"}' };
    });
    callThisPc.mockReset();
    callThisPc.mockImplementation(async (cmd: string) =>
      cmd === "voice_answer" ? { raw: '{"meant":"talk","do":"answer","say":"About 90 degrees."}', spoken: true } : null,
    );
    const r = await voice.respond("boiling point at 3000 metres?", "");
    expect(r).toMatchObject({ do: "answer", say: "About 90 degrees.", spoken: true });
    expect(prompts[0]).toContain("A stronger model can be asked: Claude Code.");
    const asked = callThisPc.mock.calls.find((c) => c[0] === "voice_answer");
    expect(asked![1].prompt).toContain("never reply with");
    expect(callThisPc.mock.calls.some((c) => c[0] === "voice_log_add" && c[1].turn.said === "asked Claude Code")).toBe(
      true,
    );
    // The log says how strong the talker picked by hand is.
    const logged = callThisPc.mock.calls.find((c) => c[0] === "voice_log_add");
    expect(logged![1].turn.grade).toBe("strong (table 60)");
    appSettings.value.brain.models = models;
  });

  it("no stronger model is offered when asking is off or the paid agent is at its limit", async () => {
    const prompts: string[] = [];
    freeDecide.mockImplementation(async (_s: string, p: string) => {
      prompts.push(p);
      return { by: "x", text: '{"meant":"talk","do":"answer","say":"Hi."}' };
    });
    callThisPc.mockResolvedValue(null);
    voice.status = status({ thinker: "free", ask_paid: false });
    await voice.respond("hi", "");
    voice.status = status({ thinker: "free", ask_paid: true });
    voice.paidLimitAt = Date.now();
    await voice.respond("hi", "");
    voice.paidLimitAt = 0;
    expect(prompts.every((p) => !p.includes("A stronger model can be asked"))).toBe(true);
  });
});

describe("the talker passes every action to the judge (PLAN-VOICE-HANDS 14)", () => {
  const status = (values: Record<string, unknown>) =>
    ({
      running: true,
      settings: { on: true, speak_lang: "en", listen_lang: "en", decide_here: false, log: true, ...values },
    }) as never;
  /** A fake talker (Cloudflare, by its setup) and a fake judge (Gemini, by its setup; the paid agent without one). */
  function fakes(
    talker: () => string,
    judge: () => string,
    paid = () => '{"meant":"talk","do":"answer","say":"Paid."}',
  ) {
    const calls: { who: string; system: string; prompt: string }[] = [];
    const spoken: string[] = [];
    callThisPc.mockReset();
    callThisPc.mockImplementation(
      async (cmd: string, a: { setup?: string; via?: string; system?: string; prompt?: string; text?: string }) => {
        if (cmd === "voice_speak" && a.text) spoken.push(a.text);
        if (cmd !== "voice_answer") return null;
        const who = a.via === "setup" ? (JSON.parse(a.setup!).endpoints[0].id as string) : "claude";
        calls.push({ who, system: a.system ?? "", prompt: a.prompt ?? "" });
        const raw = who === "cloudflare" ? talker() : who === "gemini" ? judge() : paid();
        return { raw, spoken: false };
      },
    );
    return { calls, spoken };
  }
  beforeEach(() => {
    voice.status = status({});
    voice.have = { cloudflareUrl: CF_URL, geminiKey: true, claude: true, models: [] };
    voice.keySaved();
  });

  it("plain talk stays with the talker: the judge is not asked", async () => {
    const { calls } = fakes(
      () => '{"meant":"talk","do":"answer","say":"Hello there."}',
      () => "{}",
    );
    expect(await voice.respond("hello", "")).toMatchObject({ do: "answer", say: "Hello there." });
    expect(calls.map((c) => c.who)).toEqual(["cloudflare"]);
    expect(calls[0].system).toContain('{"do":"pass"');
  });

  it("a talker answer not marked plain talk is never kept: words for the chat go to the judge (Windows log 2026-12-23)", async () => {
    for (const [words, raw] of [
      ["tell the chat to check the ad status", '{"meant":"act","do":"answer","say":"Got it! Let me check."}'],
      ["ask the agent how the test went", '{"do":"answer","say":"Sure thing, I will check it for you."}'],
      ["send it a note about the budget", '{"meant":"","do":"answer","say":"Sure, sending it now."}'],
    ]) {
      voice.history = [];
      const { calls } = fakes(
        () => raw,
        () => '{"do":"chat","message":"Check the ad status."}',
      );
      const r = await voice.respond(words, "");
      expect(r).toMatchObject({ do: "chat", message: "Check the ad status." });
      expect(calls.map((c) => c.who)).toEqual(["cloudflare", "gemini"]);
    }
    const { calls } = fakes(
      () => "{}",
      () => "{}",
    );
    await voice.respond("hi", "");
    expect(calls[0].system).toContain('"meant"');
  });

  it("an action the talker tried itself is never run: the judge decides the same turn", async () => {
    const { calls, spoken } = fakes(
      () => '{"do":"pc","act":"open_url","target":"https://example.com","say":"Opening it."}',
      () => '{"do":"pc","act":"open_url","target":"https://www.dhakapost.com","say":"Opening Dhaka Post."}',
    );
    const r = await voice.respond("open Dhaka Post", "");
    expect(r).toMatchObject({ do: "pc", target: "https://www.dhakapost.com" });
    expect(calls.map((c) => c.who)).toEqual(["cloudflare", "gemini"]);
    // The judge gets the whole case (the same prompt) and is told the talker passed it on.
    expect(calls[1].prompt.startsWith(calls[0].prompt)).toBe(true);
    expect(calls[1].prompt).toContain("passed this turn to you, the judge");
    expect(calls[1].system).not.toContain('{"do":"pass"');
    expect(spoken).toEqual(["One moment."]);
    const logged = callThisPc.mock.calls.filter((c) => c[0] === "voice_log_add").map((c) => c[1].turn);
    expect(logged.at(-1).by).toMatch(/^Gemini free \(.+\) in \d+\.\d s decided \(Cloudflare free .+ passed it on\)$/);
  });

  it("adding a note, reminder or task, a plan and a take-back are actions: the judge decides them (PLAN-VOICE-HANDS 26)", async () => {
    const replies: [string, string][] = [
      ["remember the test note", '{"do":"note_add","about":"me","title":"t","body":"test note","say":"Noted."}'],
      ["remind me at ten", '{"do":"remind","about":"","text":"test reminder","at":"10:00","say":"OK."}'],
      [
        "check the site daily",
        '{"do":"task_add","title":"c","what":"check the test site","repeat":"daily","say":"OK."}',
      ],
      ["write a plan in it", '{"do":"plan","about":"Jagnar","job":"a test plan","say":"Handing it over."}'],
      ["no take that back", '{"do":"take_back","say":"Removing it."}'],
    ];
    for (const [words, raw] of replies) {
      voice.history = [];
      const { calls } = fakes(
        () => raw,
        () => raw,
      );
      const r = await voice.respond(words, "");
      expect(r.do).toBe(JSON.parse(raw).do);
      expect(calls.map((c) => c.who)).toEqual(["cloudflare", "gemini"]);
    }
  });

  it("an unsure talker passes with its own short line; an unknown do with words is not taken as an answer", async () => {
    const { calls, spoken } = fakes(
      () => '{"do":"pass","say":"Let me check."}',
      () => '{"do":"app","action":"listening:stay","say":"I will keep listening."}',
    );
    expect(await voice.respond("keep listening", "")).toMatchObject({ do: "app", action: "listening:stay" });
    expect(spoken).toEqual(["Let me check."]);
    const second = fakes(
      () => '{"do":"open_page","say":"I opened it for you."}',
      () => '{"meant":"talk","do":"answer","say":"Which page do you mean?"}',
    );
    expect(await voice.respond("open that page", "")).toMatchObject({ say: "Which page do you mean?" });
    expect(second.calls.map((c) => c.who)).toEqual(["cloudflare", "gemini"]);
    expect(calls.length).toBe(2);
  });

  it("the judge failing: the paid agent decides, and the log says why", async () => {
    const { calls } = fakes(
      () => '{"do":"search","query":"weather Dhaka"}',
      () => {
        throw new Error("Gemini: 429 quota");
      },
      () => '{"do":"search","query":"weather in Dhaka today"}',
    );
    expect(await voice.respond("what is the weather in Dhaka", "")).toMatchObject({
      do: "search",
      query: "weather in Dhaka today",
    });
    expect(calls.map((c) => c.who)).toEqual(["cloudflare", "gemini", "claude"]);
    const logged = callThisPc.mock.calls.filter((c) => c[0] === "voice_log_add").map((c) => c[1].turn);
    expect(logged.at(-1).by).toMatch(/^Claude Code \(claude-haiku-5-5\) in .* decided/);
    expect(logged.at(-1).fell).toMatch(/Gemini free .* failed after \d+\.\d s: Gemini: 429/);
  });

  it("no sign of trouble: the judge is not called (one call per plain turn)", async () => {
    const { calls } = fakes(
      () => '{"meant":"talk","do":"answer","say":"It is sunny."}',
      () => "{}",
    );
    await voice.respond("how are you today", "");
    await voice.respond("tell me a short joke", "");
    expect(calls.map((c) => c.who)).toEqual(["cloudflare", "cloudflare"]);
    const logged = callThisPc.mock.calls.filter((c) => c[0] === "voice_log_add").map((c) => c[1].turn);
    expect(logged.every((t) => !t.judge)).toBe(true);
  });

  it("the talker marks trouble (corrects, repeats, unsure): the judge's answer replaces its own", async () => {
    for (const [trouble, why, words] of [
      ["corrects", "the user corrects it", "no that is wrong"],
      ["repeats", "the user repeats a request", "I asked you for the weather"],
      ["unsure", "the talker is not sure", "what was the name of that film"],
    ]) {
      const { calls } = fakes(
        () => `{"meant":"talk","do":"answer","trouble":"${trouble}","say":"Talker words."}`,
        () => '{"meant":"talk","do":"answer","say":"Judge words."}',
      );
      expect(await voice.respond(words, "")).toMatchObject({ say: "Judge words." });
      expect(calls.map((c) => c.who)).toEqual(["cloudflare", "gemini"]);
      expect(calls[1].prompt).toContain(`The judge steps in on this turn: ${why}`);
      const logged = callThisPc.mock.calls.filter((c) => c[0] === "voice_log_add").map((c) => c[1].turn);
      expect(logged.at(-1).judge).toBe(`stepped in: ${why}`);
    }
  });

  it("plain talk that says something was done: the judge steps in", async () => {
    const { calls } = fakes(
      () => '{"meant":"talk","do":"answer","claims":true,"say":"I opened Dhaka Post for you."}',
      () => '{"do":"pc","act":"open_url","target":"https://www.dhakapost.com","say":"Opening Dhaka Post."}',
    );
    expect(await voice.respond("show me dhaka post", "")).toMatchObject({ do: "pc" });
    expect(calls.map((c) => c.who)).toEqual(["cloudflare", "gemini"]);
    const logged = callThisPc.mock.calls.filter((c) => c[0] === "voice_log_add").map((c) => c[1].turn);
    expect(logged.at(-1).judge).toBe("stepped in: plain talk says something was done");
  });

  it("the user says nearly the same within a minute: the judge takes the turn, the talker is not asked", async () => {
    vi.useFakeTimers({ toFake: ["Date"] });
    const { calls } = fakes(
      () => '{"meant":"talk","do":"answer","say":"Sure."}',
      () => '{"do":"app","action":"listening:stay","say":"Keep listening is on."}',
    );
    await voice.respond("please keep listening to me", "");
    vi.setSystemTime(Date.now() + 20_000);
    expect(await voice.respond("please keep on listening to me", "")).toMatchObject({ do: "app" });
    expect(calls.map((c) => c.who)).toEqual(["cloudflare", "gemini"]);
    const logged = callThisPc.mock.calls.filter((c) => c[0] === "voice_log_add").map((c) => c[1].turn);
    expect(logged.at(-1).judge).toBe("stepped in: the user said nearly the same a moment ago");
    // More than a minute later the same words are a new request.
    vi.setSystemTime(Date.now() + 61_000);
    await voice.respond("please keep on listening to me", "");
    vi.useRealTimers();
    expect(calls.map((c) => c.who)).toEqual(["cloudflare", "gemini", "cloudflare"]);
  });

  it("while a chat is followed a light talker is not asked: the judge decides the turn (PLAN-VOICE-HANDS 34)", async () => {
    const { calls } = fakes(
      () => '{"meant":"talk","do":"answer","say":"Got it, asking the chat now."}',
      () => '{"do":"chat","message":"what is left to do"}',
    );
    voice.chatFollow = { window: "main|p1", read: true, voiceOf: "declined" };
    try {
      expect(await voice.respond("what is left to do", "")).toMatchObject({ do: "chat" });
    } finally {
      voice.chatFollow = null;
    }
    expect(calls.map((c) => c.who)).toEqual(["gemini"]);
  });

  it("an answer dropped because the user went on is logged as dropped, not as said (PLAN-VOICE-HANDS 35)", () => {
    fakes(
      () => "{}",
      () => "{}",
    );
    (voice as unknown as { handle(e: object): void }).handle({ ev: "stale", id: "t2-1" });
    const logged = callThisPc.mock.calls.filter((c) => c[0] === "voice_log_add").map((c) => c[1].turn);
    expect(logged).toHaveLength(1);
    expect(logged[0].route).toBe("dropped");
  });

  it("a project named word for word but not looked up: the judge steps in and finds it; known or no name = no judge", async () => {
    const { calls } = fakes(
      () => '{"meant":"talk","do":"answer","say":"It is going well."}',
      () => '{"do":"find","name":"Jagnar","kind":"project","say":"Give me a moment."}',
    );
    const answer = callThisPc.getMockImplementation()!;
    let named: unknown = [{ kind: "project", id: "p1", name: "Jagnar", detail: "/p/jagnar" }];
    callThisPc.mockImplementation(async (cmd: string, a: unknown) => (cmd === "voice_named" ? named : answer(cmd, a)));
    await voice.respond("how far along is jagnar", "");
    // The judge's "find" is run: Jagnar's lists are looked up for the name.
    expect(callThisPc.mock.calls.find((c) => c[0] === "voice_find")?.[1]).toMatchObject({ name: "Jagnar" });
    expect(calls.map((c) => c.who)).toEqual(["cloudflare", "gemini"]);
    expect(calls[1].prompt).toContain("the user named Jagnar (project) and it was not looked up");
    const logged = callThisPc.mock.calls.filter((c) => c[0] === "voice_log_add").map((c) => c[1].turn);
    expect(logged.at(-1).judge).toMatch(/^stepped in: the user named Jagnar \(project\)/);
    // Known in this talk already: the talker's answer stands.
    voice.known = [{ kind: "project", id: "p1", name: "Jagnar", key: "jagnar" }];
    await voice.respond("and what is left in jagnar", "");
    expect(calls.map((c) => c.who)).toEqual(["cloudflare", "gemini", "cloudflare"]);
    // Nothing named: no judge.
    voice.known = [];
    named = [];
    await voice.respond("tell me a short joke", "");
    expect(calls.map((c) => c.who)).toEqual(["cloudflare", "gemini", "cloudflare", "cloudflare"]);
  });

  it("nearly the same: most words in common, two words or more, any script", async () => {
    const { nearlySame } = await import("./voice.svelte");
    expect(nearlySame("open dhaka post", "open the dhaka post")).toBe(true);
    expect(nearlySame("open dhaka post", "close the window now")).toBe(false);
    expect(nearlySame("stop", "stop")).toBe(false);
    expect(nearlySame("ঢাকা পোস্ট খোলো", "ঢাকা পোস্ট খোলো")).toBe(true);
  });

  it("the judge's note for next time is kept, and every turn after carries the notes to the talker and the judge", async () => {
    const saved: unknown[] = [];
    const { calls } = fakes(
      () => '{"do":"pc","act":"open_url","target":"https://dhaka.example","say":"Opening."}',
      () =>
        '{"do":"pc","act":"open_url","target":"https://www.dhakapost.com","say":"Opening Dhaka Post.","note":"Dhaka Post is a news site: www.dhakapost.com"}',
    );
    const answer = callThisPc.getMockImplementation()!;
    callThisPc.mockImplementation(async (cmd: string, a: { values?: { notes?: unknown } }) => {
      if (cmd === "voice_set") {
        saved.push(a.values!.notes);
        const st = voice.status as unknown as { settings: Record<string, unknown> };
        return { ...st, settings: { ...st.settings, ...a.values } };
      }
      return answer(cmd, a);
    });
    await voice.respond("open Dhaka Post", "");
    await Promise.resolve();
    expect(calls[1].prompt).toContain('add "note"');
    expect(saved).toHaveLength(1);
    expect((saved[0] as { text: string }[])[0].text).toBe("Dhaka Post is a news site: www.dhakapost.com");
    await voice.respond("what is the news today", "");
    expect(calls.at(-1)!.prompt).toContain("Notes from earlier fixes");
    expect(calls.at(-1)!.prompt).toContain("- Dhaka Post is a news site: www.dhakapost.com");
    // Forgotten from Settings, Voice: gone from what is saved.
    // (The second turn's judge wrote the same note again: it took the old one's place, with its own time.)
    expect(saved.at(-1)).toHaveLength(1);
    await voice.forgetNote((saved.at(-1) as { at: number }[])[0].at);
    expect(saved.at(-1)).toEqual([]);
  });

  it("notes: newest first, a fix about the same thing takes its place, cut short, at most NOTES_KEPT", async () => {
    const { withNote, notesForVoice, NOTES_KEPT, NOTE_MAX } = await import("./voice.svelte");
    let notes = withNote([], "Dhaka Post is a news site", 1);
    notes = withNote(notes, "when the user says keep going they mean keep listening", 2);
    expect(notes.map((n) => n.text)).toEqual([
      "when the user says keep going they mean keep listening",
      "Dhaka Post is a news site",
    ]);
    // The same fix again updates its note (moved first) instead of adding one.
    notes = withNote(notes, "Dhaka Post is a news site, www.dhakapost.com", 3);
    expect(notes.map((n) => n.at)).toEqual([3, 2]);
    expect(withNote(notes, "   ", 4)).toBe(notes);
    expect(withNote([], "x ".repeat(200), 5)[0].text.length).toBe(NOTE_MAX);
    let many = notes;
    for (let i = 0; i < 30; i++) many = withNote(many, `topic${i} means thing${i}`, 10 + i);
    expect(many).toHaveLength(NOTES_KEPT);
    expect(many[0].at).toBe(39);
    expect(notesForVoice([])).toBe("");
    expect(notesForVoice(many).split("\n").length).toBe(NOTES_KEPT + 2);
  });

  it("a strong model picked by hand does it all: its action is run, no judge is asked", async () => {
    voice.status = status({ thinker: "cloudflare", cf_model: "@cf/openai/gpt-oss-120b" });
    const { calls } = fakes(
      () => '{"do":"pc","act":"open_url","target":"https://www.dhakapost.com","say":"Opening."}',
      () => "{}",
    );
    expect(await voice.respond("open Dhaka Post", "")).toMatchObject({ do: "pc" });
    expect(calls.map((c) => c.who)).toEqual(["cloudflare"]);
    expect(calls[0].system).not.toContain('{"do":"pass"');
  });

  it("a light model picked by hand talks, and its action goes to the judge (picked in Decides with, else Automatic)", async () => {
    voice.status = status({ thinker: "cloudflare" });
    let { calls } = fakes(
      () => '{"do":"pc","act":"open_url","target":"https://www.dhakapost.com","say":"Opening."}',
      () => '{"do":"pc","act":"open_url","target":"https://www.dhakapost.com","say":"Opening Dhaka Post."}',
    );
    // Words unlike the turns before (nearly the same words within a minute go to the judge straight away).
    expect(await voice.respond("show me the news site Prothom Alo", "")).toMatchObject({
      do: "pc",
      say: "Opening Dhaka Post.",
    });
    expect(calls.map((c) => c.who)).toEqual(["cloudflare", "gemini"]);
    expect(calls[0].system).toContain('{"do":"pass"');
    voice.status = status({ thinker: "cloudflare", judge: "claude" });
    ({ calls } = fakes(
      () => '{"do":"pc","act":"open_url","target":"https://www.dhakapost.com","say":"Opening."}',
      () => "{}",
      () => '{"do":"pc","act":"open_url","target":"https://www.dhakapost.com","say":"Paid opens it."}',
    ));
    expect(await voice.respond("bring up my calendar in the browser", "")).toMatchObject({ say: "Paid opens it." });
    expect(calls.map((c) => c.who)).toEqual(["cloudflare", "claude"]);
  });

  it("one model in both roles answers the turn as before (no pass, no second call)", async () => {
    voice.have = { geminiKey: true, claude: true, models: [] };
    const { calls } = fakes(
      () => "{}",
      () => '{"do":"pc","act":"open_url","target":"https://www.dhakapost.com","say":"Opening."}',
    );
    expect(await voice.respond("open Dhaka Post", "")).toMatchObject({ do: "pc" });
    expect(calls.map((c) => c.who)).toEqual(["gemini"]);
    expect(calls[0].system).not.toContain('{"do":"pass"');
  });
});

describe("Try Nemotron (Settings, Voice)", () => {
  beforeEach(() => callThisPc.mockReset());

  it("asks the voice's Nemotron model the way a turn does and says how long it took", async () => {
    callThisPc.mockResolvedValueOnce(["nvidia/x", "Hello there."]);
    const r = await voice.tryNemotron();
    expect(r.ok).toBe(true);
    expect(r.text).toMatch(new RegExp(`^${NEMOTRON_FREE} answered in \\d+\\.\\d s: "Hello there\\."$`));
    const [cmd, args] = callThisPc.mock.calls[0];
    expect(cmd).toBe("core_decide");
    expect(JSON.parse(args.setup).models[0].id).toBe(`nvidia/${NEMOTRON_FREE}`);
  });

  it("a failure says why", async () => {
    callThisPc.mockRejectedValueOnce(new Error("No model could decide. nvidia: 401: Unauthorized"));
    const r = await voice.tryNemotron();
    expect(r.ok).toBe(false);
    expect(r.text).toContain("401: Unauthorized");
  });

  it("past the voice's limit it keeps waiting and gives the real time", async () => {
    vi.useFakeTimers();
    try {
      let answer: (v: [string, string]) => void = () => {};
      callThisPc.mockReturnValueOnce(new Promise((res) => (answer = res)));
      const p = voice.tryNemotron();
      await vi.advanceTimersByTimeAsync(25_000);
      answer(["nvidia/x", "Hi."]);
      const r = await p;
      expect(r.ok).toBe(false);
      expect(r.text).toMatch(/^Too slow for the voice \(20 s limit\): .* answered after 25\.0 s: "Hi\."$/);
    } finally {
      vi.useRealTimers();
    }
  });
});

describe("Try Cloudflare (Settings, Voice)", () => {
  beforeEach(() => callThisPc.mockReset());

  it("asks This PC's Workers AI account with the voice's model and says how long it took", async () => {
    callThisPc.mockImplementation(async (cmd: string) =>
      cmd === "voice_thinkers"
        ? { claude: true, models: [], cardGb: 0, ramGb: 8, cloudflareUrl: CF_URL }
        : ["cloudflare/x", "Hello."],
    );
    const r = await voice.tryCloudflare();
    expect(r.ok).toBe(true);
    expect(r.text).toMatch(/answered in \d+\.\d s: "Hello\."$/);
    const decide = callThisPc.mock.calls.find((c) => c[0] === "core_decide")!;
    expect(JSON.parse(decide[1].setup).endpoints[0].url).toBe(CF_URL);
  });

  it("without an account ID or token it says where to add them", async () => {
    callThisPc.mockImplementation(async (cmd: string) =>
      cmd === "voice_thinkers" ? { claude: true, models: [], cardGb: 0, ramGb: 8, cloudflareUrl: "" } : null,
    );
    const r = await voice.tryCloudflare();
    expect(r.ok).toBe(false);
    expect(r.text).toMatch(/Settings, Models, Cloudflare Workers AI/);
    expect(callThisPc.mock.calls.some((c) => c[0] === "core_decide")).toBe(false);
  });
});

describe("the talker knows the time", () => {
  it("gets the computer's date and time every turn", () => {
    const line = clockLine(new Date(2026, 11, 21, 7, 53));
    expect(line).toContain("Monday");
    expect(line).toContain("21 December 2026");
    expect(line).toMatch(/7:53\s?am/i);
    expect(line).toContain("never say you have no clock");
  });
});

describe("answers fit what was asked", () => {
  beforeEach(() => {
    invoke.mockReset();
    callThisPc.mockReset();
    freeDecide.mockReset();
  });
  const nemotron = () =>
    (voice.status = {
      running: true,
      settings: {
        on: true,
        thinker: "nemotron",
        talk_model: "",
        speak_lang: "en",
        listen_lang: "en",
        decide_here: false,
        log: false,
      },
    } as never);

  it("a tone written as a bare first line is used, never spoken", async () => {
    const { parseReply } = await import("./voice.svelte");
    expect(parseReply("Warm\n\nOh, the day to day! Mostly helping you.")).toEqual({
      do: "answer",
      say: "Oh, the day to day! Mostly helping you.",
      tone: "warm",
    });
    expect(parseReply("Calm down, it is fine.")).toEqual({ do: "answer", say: "Calm down, it is fine." });
  });

  it("a reply that only repeats the question is asked for once more", async () => {
    nemotron();
    let n = 0;
    callThisPc.mockImplementation(async (cmd: string, a?: { via?: string }) => {
      if (cmd !== "voice_answer" || a?.via !== "setup") return null;
      n++;
      return n === 1
        ? { raw: "Oh my goodness. What day is today?", spoken: false }
        : { raw: '{"meant":"talk","do":"answer","say":"It is Monday."}', spoken: false };
    });
    expect(await voice.respond("Oh my goodness. What day is today?", "")).toMatchObject({ say: "It is Monday." });
    expect(n).toBe(2);
  });

  it("a model that echoes twice says it lost the words, not the user's own words", async () => {
    nemotron();
    callThisPc.mockImplementation(async (cmd: string, a?: { via?: string }) =>
      cmd === "voice_answer" && a?.via === "setup"
        ? { raw: '{"meant":"talk","do":"answer","say":"What day is today?"}', spoken: false }
        : null,
    );
    const r = await voice.respond("what day is today", "");
    expect(r).toMatchObject({ do: "answer", say: "Sorry, I lost that. Say it once more?" });
  });
});

describe("a light paid talker's actions go to its reviewer (PLAN-VOICE-HANDS 39)", () => {
  it("who reviews: the pick, else the agent's reviewer; never for a strong talker, off, or the talker itself", () => {
    expect(paidReviewerOf({}, "claude-haiku-5-5", "claude-opus-5-6", false)).toBe("claude-opus-5-6");
    expect(
      paidReviewerOf({ claude_review_model: "claude-sonnet-5-6" }, "claude-haiku-5-5", "claude-opus-5-6", false),
    ).toBe("claude-sonnet-5-6");
    expect(paidReviewerOf({}, "claude-opus-5-6", "claude-opus-5-6", true)).toBe("");
    expect(paidReviewerOf({ claude_review_model: REVIEW_OFF }, "claude-haiku-5-5", "claude-opus-5-6", false)).toBe("");
    expect(paidReviewerOf({ claude_review_model: "claude-haiku-5-5" }, "claude-haiku-5-5", "x", false)).toBe("");
  });

  it("what the review decided: the same action approved, another corrected, no action stopped", () => {
    const open = '{"do":"pc","act":"open_url","target":"https://a.com","say":"Opening."}';
    expect(reviewDecision(open, open)).toBe("approved");
    expect(reviewDecision(open, '{"do":"pc","act":"open_url","target":"https://b.com","say":"Opening."}')).toBe(
      "corrected",
    );
    expect(reviewDecision(open, '{"do":"answer","say":"I will not open that."}')).toBe("stopped");
  });

  const status = (values: Record<string, unknown>) =>
    ({
      running: true,
      settings: {
        on: true,
        speak_lang: "en",
        listen_lang: "en",
        decide_here: false,
        log: true,
        thinker: "claude",
        ...values,
      },
    }) as never;
  function fakes(talker: string, reviewer: string) {
    const calls: { cmd: string; model: string; prompt: string }[] = [];
    callThisPc.mockReset();
    callThisPc.mockImplementation(async (cmd: string, a: { claudeModel?: string; prompt?: string; via?: string }) => {
      if (cmd === "voice_answer" && !a.via) {
        calls.push({ cmd, model: a.claudeModel ?? "", prompt: a.prompt ?? "" });
        return { raw: talker, spoken: false };
      }
      if (cmd === "voice_think") {
        calls.push({ cmd, model: a.claudeModel ?? "", prompt: a.prompt ?? "" });
        return reviewer;
      }
      return null;
    });
    return calls;
  }
  const logged = () => callThisPc.mock.calls.filter((c) => c[0] === "voice_log_add").map((c) => c[1].turn);
  const act = '{"do":"pc","act":"open_url","target":"https://example.com","say":"Opening it."}';
  const fixed = '{"do":"pc","act":"open_url","target":"https://www.dhakapost.com","say":"Opening Dhaka Post."}';

  beforeEach(() => {
    voice.have = { claude: true, models: [] };
    voice.history = [];
    voice.keySaved();
  });

  it("plain talk: Haiku answers alone, no reviewer", async () => {
    voice.status = status({});
    const calls = fakes('{"meant":"talk","do":"answer","say":"Hello there."}', "{}");
    expect(await voice.respond("hello", "")).toMatchObject({ do: "answer", say: "Hello there." });
    expect(calls.map((c) => [c.cmd, c.model])).toEqual([["voice_answer", "claude-haiku-5-5"]]);
  });

  it("an action: Opus reviews it before it runs, the code runs the reviewer's answer, the log says so", async () => {
    voice.status = status({});
    const calls = fakes(act, fixed);
    const r = await voice.respond("put the news site up for me", "");
    expect(r).toMatchObject({ do: "pc", target: "https://www.dhakapost.com" });
    expect(calls.map((c) => [c.cmd, c.model])).toEqual([
      ["voice_answer", "claude-haiku-5-5"],
      ["voice_think", "claude-opus-5-6"],
    ]);
    expect(calls[1].prompt.startsWith(calls[0].prompt)).toBe(true);
    const last = logged().at(-1);
    expect(last.by).toMatch(
      /^Claude Code \(claude-opus-5-6\) in .* decided \(Claude Code \(claude-haiku-5-5\) .* passed it on\)$/,
    );
    expect(last.judge).toBe("decided, review corrected");
  });

  it("a strong talker picked by hand acts alone; reviewer off: Haiku acts alone, as the user chose", async () => {
    voice.status = status({ claude_talk_model: "claude-opus-5-6" });
    let calls = fakes(act, fixed);
    expect(await voice.respond("open it", "")).toMatchObject({ do: "pc", target: "https://example.com" });
    expect(calls.map((c) => [c.cmd, c.model])).toEqual([["voice_answer", "claude-opus-5-6"]]);

    voice.status = status({ claude_review_model: REVIEW_OFF });
    calls = fakes(act, fixed);
    expect(await voice.respond("open it", "")).toMatchObject({ do: "pc", target: "https://example.com" });
    expect(calls.map((c) => c.cmd)).toEqual(["voice_answer"]);
  });
});
