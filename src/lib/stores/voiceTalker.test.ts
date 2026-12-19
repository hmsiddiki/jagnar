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
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "core_decide") return ["nvidia", '{"do":"answer","say":"Hello."}'];
      return null;
    });
    callThisPc.mockResolvedValue(null);
    const r = await voice.respond("hello", "");
    expect(r).toMatchObject({ say: "Hello." });
    const decide = invoke.mock.calls.find((c) => c[0] === "core_decide");
    expect(JSON.parse(decide![1].setup).models[0].id).toBe(`nvidia/${NEMOTRON_FREE}`);
    expect(callThisPc.mock.calls.some((c) => c[0] === "voice_answer")).toBe(false);
  });

  it("when Nemotron free fails, the warm session answers", async () => {
    voice.status = settingsWith({ thinker: "nemotron" }) as never;
    invoke.mockImplementation(async (cmd: string) => {
      if (cmd === "core_decide") throw new Error("429");
      return null;
    });
    callThisPc.mockImplementation(async (cmd: string) =>
      cmd === "voice_answer" ? { raw: '{"do":"answer","say":"From the warm one."}', spoken: false } : null,
    );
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
