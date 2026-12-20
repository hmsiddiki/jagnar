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

const { talkerOf, localNemotronOffered, nemotronSetup, workSettings, voice, NEMOTRON_FREE, NEMOTRON_LOCAL } =
  await import("./voice.svelte");

describe("who talks for the voice", () => {
  it("Automatic is Nemotron free with an NVIDIA key, else Claude Code, else the free models", () => {
    expect(talkerOf({ thinker: "" }, { nvidiaKey: true, claude: true })).toBe("nemotron");
    expect(talkerOf({ thinker: "" }, { nvidiaKey: false, claude: true })).toBe("claude");
    expect(talkerOf(undefined, { claude: false })).toBe("free");
    // Not read yet: the warm session is tried (the free models answer when it cannot).
    expect(talkerOf(undefined, {})).toBe("claude");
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
    callThisPc.mockImplementation(async (cmd: string) =>
      cmd === "core_decide" ? ["nvidia", '{"do":"answer","say":"Hello."}'] : null,
    );
    const r = await voice.respond("hello", "");
    expect(r).toMatchObject({ say: "Hello." });
    // core_decide is This PC core's command: the window itself has none ("Command core_decide not found").
    expect(invoke.mock.calls.some((c) => c[0] === "core_decide")).toBe(false);
    const decide = callThisPc.mock.calls.find((c) => c[0] === "core_decide");
    expect(JSON.parse(decide![1].setup).models[0]).toMatchObject({
      id: `nvidia/${NEMOTRON_FREE}`,
      thinkBudget: 256,
      idleSecs: 20,
    });
    expect(callThisPc.mock.calls.some((c) => c[0] === "voice_answer")).toBe(false);
  });

  it("when Nemotron free fails, the warm session answers", async () => {
    voice.status = settingsWith({ thinker: "nemotron" }) as never;
    callThisPc.mockImplementation(async (cmd: string) => {
      if (cmd === "core_decide") throw new Error("429");
      return cmd === "voice_answer" ? { raw: '{"do":"answer","say":"From the warm one."}', spoken: false } : null;
    });
    const r = await voice.respond("hello", "");
    expect(r).toMatchObject({ say: "From the warm one." });
  });

  it("the free models are asked straight away when chosen", async () => {
    voice.status = settingsWith({ thinker: "free" }) as never;
    freeDecide.mockResolvedValue({ by: "x", text: '{"do":"answer","say":"Free."}' });
    callThisPc.mockResolvedValue(null);
    const r = await voice.respond("hello", "");
    expect(r).toMatchObject({ say: "Free." });
    expect(callThisPc.mock.calls.some((c) => c[0] === "voice_answer")).toBe(false);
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
    expect(again![1].goal).toContain("send the list");
    expect(again![1].goal).toContain("the same act failed twice");
    expect(again![1].goal).toContain("1. click 0 -> FAILED");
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

  it("Nemotron free gives 429: the next layer answers that turn only, Nemotron is asked again next turn, the switch is said once", async () => {
    // An earlier test failed Nemotron: 40 minutes later it is tried again, and a new switch is said.
    vi.useFakeTimers({ toFake: ["Date"] });
    vi.setSystemTime(Date.now() + 40 * 60_000);
    voice.status = status({ thinker: "nemotron" });
    voice.have = { nvidiaKey: true, claude: true, models: [] };
    let nemotronCalls = 0;
    const spoken: string[] = [];
    callThisPc.mockImplementation(async (cmd: string, a: { text?: string }) => {
      if (cmd === "core_decide") {
        nemotronCalls++;
        throw new Error("NVIDIA NIM: 429 Too Many Requests");
      }
      if (cmd === "voice_answer") return { raw: '{"do":"answer","say":"Next layer."}', spoken: false };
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
    expect(last.by).toMatch(/^Claude Code in \d+\.\d s$/);
  });

  it("a refused key is not asked again on every turn: the next layer answers until the key changes", async () => {
    voice.status = status({ thinker: "nemotron" });
    voice.have = { nvidiaKey: true, claude: true, models: [] };
    voice.keySaved();
    let nemotronCalls = 0;
    callThisPc.mockImplementation(async (cmd: string) => {
      if (cmd === "core_decide") {
        nemotronCalls++;
        throw new Error("No model could decide. nvidia: 401: Unauthorized");
      }
      if (cmd === "voice_answer") return { raw: '{"do":"answer","say":"Next layer."}', spoken: false };
      return null;
    });
    await voice.respond("hello", "");
    await voice.respond("hello again", "");
    expect(nemotronCalls).toBe(1);
    voice.keySaved();
  });

  it("a stronger model is offered to the talker, and its answer is said with an asked line in the log", async () => {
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
      cmd === "voice_answer" ? { raw: '{"do":"answer","say":"About 90 degrees."}', spoken: true } : null,
    );
    const r = await voice.respond("boiling point at 3000 metres?", "");
    expect(r).toMatchObject({ do: "answer", say: "About 90 degrees.", spoken: true });
    expect(prompts[0]).toContain("A stronger model can be asked: Claude Code.");
    const asked = callThisPc.mock.calls.find((c) => c[0] === "voice_answer");
    expect(asked![1].prompt).toContain("never reply with");
    expect(callThisPc.mock.calls.some((c) => c[0] === "voice_log_add" && c[1].turn.said === "asked Claude Code")).toBe(
      true,
    );
  });

  it("no stronger model is offered when asking is off or the paid agent is at its limit", async () => {
    const prompts: string[] = [];
    freeDecide.mockImplementation(async (_s: string, p: string) => {
      prompts.push(p);
      return { by: "x", text: '{"do":"answer","say":"Hi."}' };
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
