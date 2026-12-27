import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { callThisPc } = await import("$lib/remote");
const { voice, VOICE_SYSTEM, parseReply } = await import("./voice.svelte");

type Call = { cmd: string; args: Record<string, unknown> };

/** The model's replies in turn, the core's answers by command; the prompts and every core call are kept. */
function setup(replies: string[], core: Record<string, (args: Record<string, unknown>) => unknown> = {}) {
  const prompts: string[] = [];
  const calls: Call[] = [];
  vi.mocked(callThisPc).mockImplementation((async (cmd: string, args: Record<string, unknown>) => {
    calls.push({ cmd, args });
    if (cmd === "voice_answer") {
      prompts.push(String(args.prompt ?? ""));
      return { raw: replies.shift() ?? "", spoken: false, firstWordsMs: 1, totalMs: 1 };
    }
    if (core[cmd]) return core[cmd](args);
    return cmd === "voice_see" ? { windows: [] } : [];
  }) as never);
  const routes = () =>
    calls.filter((c) => c.cmd === "voice_log_add").map((c) => (c.args.turn as { route: string }).route);
  const sent = (cmd: string) => calls.filter((c) => c.cmd === cmd);
  return { prompts, calls, routes, sent };
}

beforeEach(() => {
  voice.status = { running: false, settings: { claude_review_model: "off", decide_here: false } } as never;
  voice.pending = null;
  voice.heardMe = null;
  voice.history = [];
});

describe("the voice uses Jagnar's own tools (PLAN-SELF 5)", () => {
  it("'find the jagnar project on the Mac' looks on the Mac and the answer uses the path found", async () => {
    const path = "/Users/neel/Documents/projects/jagnar";
    const t = setup(
      [
        '{"do":"machine_files","machine":"Mac-mini","action":"find","path":"~","name":"jagnar"}',
        `{"do":"answer","say":"It is in ${path} on the Mac."}`,
      ],
      { voice_machine_files: () => ({ text: path }) },
    );
    const r = await voice.respond("find the jagnar project on the Mac", "");
    expect(t.sent("voice_machine_files")[0].args).toEqual({
      machine: "Mac-mini",
      action: "find",
      path: "~",
      name: "jagnar",
    });
    expect(t.prompts[1]).toContain("Found in Jagnar");
    expect(t.prompts[1]).toContain(path);
    expect(r).toMatchObject({ do: "answer" });
    expect(r.do === "answer" && r.say).toContain(path);
    expect(t.routes()).toContain("machine files");
  });

  it("a second lookup in the same turn is not made", async () => {
    const t = setup(['{"do":"machines"}', '{"do":"machines"}'], {
      voice_machines: () => ({ text: "This machine: Windows-PC\n- Mac-mini (desktop, online)" }),
    });
    const r = await voice.respond("what machines do I have", "");
    expect(t.sent("voice_machines")).toHaveLength(1);
    expect(r.do).toBe("answer");
    expect(t.routes().filter((x) => x === "machines")).toHaveLength(2);
  });

  it("'how do I run a plan' is answered from Jagnar's help", async () => {
    const t = setup(
      ['{"do":"help","question":"how do I run a plan"}', '{"do":"answer","say":"Open the plan and press Run."}'],
      { voice_help: () => ({ text: "## Plans: running a plan\nOpen the plan, then Run the plan." }) },
    );
    const r = await voice.respond("how do I run a plan", "");
    expect(t.sent("voice_help")[0].args).toEqual({ question: "how do I run a plan" });
    expect(t.prompts[1]).toContain("Run the plan");
    expect(r).toMatchObject({ do: "answer", say: "Open the plan and press Run." });
    expect(t.routes()).toContain("help");
  });

  it("a setting is read from the core", async () => {
    const t = setup(['{"do":"settings","key":"voice.wake"}', '{"do":"answer","say":"Your wake word is on."}'], {
      voice_settings_get: () => ({ text: "voice.wake: true" }),
    });
    await voice.respond("is my wake word on", "");
    expect(t.sent("voice_settings_get")[0].args).toEqual({ key: "voice.wake" });
    expect(t.prompts[1]).toContain("voice.wake: true");
    expect(t.routes()).toContain("settings");
  });

  const stayOff = '{"do":"setting_change","key":"voice.stay","value":false,"say":"Shall I turn off keep listening?"}';
  const coreSettings = {
    voice_settings_check: () => ({ text: "voice.stay: true -> false" }),
    voice_settings_set: () => ({ text: "Changed voice.stay: true -> false." }),
  };

  it("'turn off keep listening' asks first; nothing changes before the yes; the yes changes it", async () => {
    const t = setup([stayOff, '{"means":"yes"}', '{"do":"answer","say":"Keep listening is off now."}'], coreSettings);
    const r = await voice.respond("turn off keep listening", "");
    expect(r).toMatchObject({ do: "setting_change", say: "Shall I turn off keep listening?" });
    expect(voice.pending).toMatchObject({ act: "setting_change", target: "voice.stay" });
    expect(t.sent("voice_settings_check")).toHaveLength(1);
    expect(t.sent("voice_settings_set")).toHaveLength(0);
    const yes = await voice.respond("yes", "");
    expect(t.sent("voice_settings_set").map((c) => c.args)).toEqual([{ key: "voice.stay", value: false }]);
    expect(yes).toMatchObject({ do: "answer", say: "Keep listening is off now." });
    expect(t.prompts.at(-1)).toContain("Changed voice.stay");
    expect(voice.pending).toBeNull();
    expect(t.routes().filter((x) => x === "setting change")).toHaveLength(2);
  });

  it("'set the listening sign to bubble' asks first and a no changes nothing", async () => {
    const t = setup(
      [
        '{"do":"setting_change","key":"voice.sign","value":"bubble","say":"Shall I set the listening sign to the bubble?"}',
        '{"means":"no"}',
      ],
      {
        voice_settings_check: () => ({ text: 'voice.sign: "ring" -> "bubble"' }),
        voice_settings_set: () => ({ text: "changed" }),
      },
    );
    const r = await voice.respond("set the listening sign to bubble", "");
    expect(r.do).toBe("setting_change");
    const no = await voice.respond("no, leave it", "");
    expect(no).toMatchObject({ do: "answer", say: "OK, I left it as it is." });
    expect(t.sent("voice_settings_set")).toHaveLength(0);
    expect(voice.pending).toBeNull();
    // A yes after that answers nothing.
    await voice.respond("yes", "");
    expect(t.sent("voice_settings_set")).toHaveLength(0);
  });

  it("a yes not in the user's own voice, or not clearly a yes, changes nothing", async () => {
    const t = setup([stayOff, '{"means":"yes"}'], coreSettings);
    await voice.respond("turn off keep listening", "");
    voice.heardMe = false;
    const r = await voice.respond("yes", "");
    expect(r.do === "answer" && r.say).toContain("did not sound like you");
    expect(t.sent("voice_settings_set")).toHaveLength(0);

    voice.heardMe = null;
    const u = setup([stayOff, '{"means":"other"}', '{"do":"confirm","yes":true}'], coreSettings);
    await voice.respond("turn off keep listening", "");
    const unclear = await voice.respond("hmm maybe", "");
    expect(unclear.do === "answer" && unclear.say).toContain("did not hear a clear yes");
    expect(u.sent("voice_settings_set")).toHaveLength(0);
  });

  it("a setting the core refuses is not asked: the talker gets the reason and the settings", async () => {
    const t = setup(
      [
        '{"do":"setting_change","key":"voice.listen_forever","value":false}',
        '{"do":"setting_change","key":"voice.stay","value":false,"say":"Shall I turn off keep listening?"}',
      ],
      {
        voice_settings_check: (a) => {
          if (a.key !== "voice.stay")
            throw new Error("Nothing was changed: there is no setting named voice.listen_forever");
          return { text: "voice.stay: true -> false" };
        },
        voice_settings_get: () => ({ text: 'Voice settings: {"stay":true}' }),
      },
    );
    const r = await voice.respond("stop listening all the time", "");
    expect(t.prompts[1]).toContain("no setting named voice.listen_forever");
    expect(t.prompts[1]).toContain('"stay":true');
    expect(r).toMatchObject({ do: "setting_change", key: "voice.stay" });
  });

  it("a command on another machine runs only after the yes, and the talker sums up its output", async () => {
    const t = setup(
      [
        '{"do":"machine_run","machine":"neel-X390","command":"df -h","say":"Shall I run df -h on neel-X390?"}',
        '{"means":"yes"}',
        '{"do":"answer","say":"The disk is 40 percent full."}',
      ],
      { voice_machine_run: () => ({ text: "/dev/sda1 100G 40G 60G 40% /\n[Exit code 0]" }) },
    );
    await voice.respond("how full is the disk on the laptop", "");
    expect(voice.pending).toMatchObject({ act: "machine_run", target: "neel-X390" });
    expect(t.sent("voice_machine_run")).toHaveLength(0);
    const r = await voice.respond("yes do it", "");
    expect(t.sent("voice_machine_run").map((c) => c.args)).toEqual([{ machine: "neel-X390", command: "df -h" }]);
    expect(t.prompts.at(-1)).toContain("40%");
    expect(r).toMatchObject({ do: "answer", say: "The disk is 40 percent full." });
    expect(t.routes()).toContain("machine run");
  });

  it("the replies are read and the rules are short", () => {
    expect(parseReply('{"do":"machine_files","machine":"Mac","action":"find","name":"jagnar"}')).toEqual({
      do: "machine_files",
      machine: "Mac",
      action: "find",
      path: "~",
      name: "jagnar",
    });
    expect(parseReply('{"do":"machine_files","machine":"Mac","action":"find"}').do).toBe("answer");
    expect(parseReply('{"do":"settings"}')).toEqual({ do: "settings", key: "" });
    expect(parseReply('{"do":"setting_change","key":"voice.sign","value":"bubble","say":"OK?"}')).toEqual({
      do: "setting_change",
      key: "voice.sign",
      value: "bubble",
      say: "OK?",
    });
    expect(parseReply('{"do":"machine_run","machine":"Mac","say":"x"}').do).toBe("answer");
    expect(VOICE_SYSTEM).toContain('{"do":"machine_files"');
    expect(VOICE_SYSTEM).toContain('{"do":"setting_change"');
  });
});
