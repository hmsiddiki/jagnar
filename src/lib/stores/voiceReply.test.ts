import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { loggedSaid, parseReply, spellingOf, VOICE_SYSTEM } = await import("./voice.svelte");

describe("what the voice assistant does with the model's reply", () => {
  it("says an answer", () => {
    expect(parseReply('{"do":"answer","say":"Two plus two is four."}')).toEqual({
      do: "answer",
      say: "Two plus two is four.",
    });
  });

  it("finds the JSON inside other words", () => {
    expect(parseReply('Sure:\n```json\n{"do":"read_on"}\n```')).toEqual({ do: "read_on" });
    expect(parseReply('{"do":"go_on"}')).toEqual({ do: "go_on" });
    expect(parseReply('{"do":"read_off"}')).toEqual({ do: "read_off" });
    expect(parseReply('{"do":"app","action":"listening:stay","say":"I will keep listening."}')).toEqual({
      do: "app",
      action: "listening:stay",
      say: "I will keep listening.",
    });
    // A wrong "do" with a valid action id: the action counts, the JSON is never spoken.
    expect(parseReply('{"do":"listen","action":"listening:stay"}')).toEqual({
      do: "app",
      action: "listening:stay",
      say: "",
    });
  });

  it("ends the talk when the user is done", () => {
    expect(parseReply('{"do":"end","say":"Bye, boss."}')).toEqual({ do: "end", say: "Bye, boss." });
    expect(parseReply('{"do":"end"}')).toEqual({ do: "end", say: "OK." });
  });

  it("keeps a taught wake word as the helper does", () => {
    expect(spellingOf("Hey, can you see?")).toBe("canyousee");
    expect(spellingOf("Hey, Caluv.")).toBe("caluv");
    expect(spellingOf("Caluv")).toBeNull();
    expect(spellingOf("Hey")).toBeNull();
    expect(spellingOf("Hey can you see this file")).toBeNull();
  });

  it("sends to the chat only with a message", () => {
    expect(parseReply('{"do":"chat","message":"Add a test for the cart"}')).toEqual({
      do: "chat",
      message: "Add a test for the cart",
    });
    expect(parseReply('{"do":"chat","message":""}').do).toBe("answer");
  });

  it("says plain text as it is, without markdown marks", () => {
    expect(parseReply("**It is** four.")).toEqual({ do: "answer", say: "It is four." });
    expect(parseReply("")).toEqual({ do: "answer", say: "Sorry, I have no answer for that." });
  });
  it("reads an app action (A1) and refuses one without an action", () => {
    expect(parseReply('{"do":"app","action":"settings:voice","say":"Opening voice settings."}')).toEqual({
      do: "app",
      action: "settings:voice",
      say: "Opening voice settings.",
    });
    expect(parseReply('{"do":"app","say":"Done."}')).toEqual({ do: "answer", say: "Done." });
  });

  it("reads actions on the computer (A2) and refuses unknown ones", () => {
    expect(parseReply('{"do":"pc","act":"open_app","target":"Spotify","say":"Opening Spotify."}')).toEqual({
      do: "pc",
      act: "open_app",
      target: "Spotify",
      say: "Opening Spotify.",
    });
    expect(parseReply('{"do":"pc","act":"find","target":"tax report"}').do).toBe("pc");
    // Not on the list (nothing removes anything), or nothing to act on: said as an answer if there is one.
    expect(parseReply('{"do":"pc","act":"delete_file","target":"a.txt","say":"Deleted."}')).toEqual({
      do: "answer",
      say: "Deleted.",
    });
    expect(parseReply('{"do":"pc","act":"open_app","target":"","say":"Which app?"}')).toEqual({
      do: "answer",
      say: "Which app?",
    });
  });

  it("asks for a web search only with words to search for (S6)", () => {
    expect(parseReply('{"do":"search","query":"weather in Dhaka today"}')).toEqual({
      do: "search",
      query: "weather in Dhaka today",
    });
    // PLAN-SEARCH 2: a weather question names its place, a news one says so.
    expect(parseReply('{"do":"search","query":"weather Dhaka","weather":" Dhaka, Bangladesh "}')).toEqual({
      do: "search",
      query: "weather Dhaka",
      weather: "Dhaka, Bangladesh",
    });
    expect(parseReply('{"do":"search","query":"Bangladesh cricket","news":true,"weather":""}')).toEqual({
      do: "search",
      query: "Bangladesh cricket",
      news: true,
    });
    expect(parseReply('{"do":"search","query":" ","say":"Let me check."}')).toEqual({
      do: "answer",
      say: "Let me check.",
    });
  });

  it("asks for a picture only with words describing it (PLAN-VOICE-HANDS 12)", () => {
    expect(parseReply('{"do":"picture","prompt":" a red fox in snow, watercolour "}')).toEqual({
      do: "picture",
      prompt: "a red fox in snow, watercolour",
    });
    expect(parseReply('{"do":"picture","prompt":"","say":"What should it show?"}')).toEqual({
      do: "answer",
      say: "What should it show?",
    });
  });

  it("reads a yes or no to its question", () => {
    expect(parseReply('{"do":"confirm","yes":true}')).toEqual({ do: "confirm", yes: true });
    expect(parseReply('{"do":"confirm","yes":false}')).toEqual({ do: "confirm", yes: false });
    expect(parseReply('{"do":"confirm","yes":"yes"}').do).toBe("answer");
  });

  it("lets go of talk not meant for it while keeping listening", () => {
    expect(parseReply('{"do":"ignore"}')).toEqual({ do: "ignore" });
  });
});

describe("keep listening by voice", () => {
  it("switches it on and off with the same call as the Settings switch", async () => {
    vi.resetModules();
    const set = vi.fn().mockResolvedValue(undefined);
    vi.doMock("$lib/stores/voice.svelte", () => ({ voice: { set } }));
    vi.doMock("$lib/stores/ui.svelte", () => ({ ui: {} }));
    vi.doMock("$lib/stores/projects.svelte", () => ({ projects: { list: [] } }));
    vi.doMock("$lib/stores/masters.svelte", () => ({
      masters: { tree: [], find: () => undefined },
      displayName: () => "",
      parentOf: () => null,
    }));
    vi.doMock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
    vi.doMock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));
    const { actionsForVoice, runVoiceAction } = await import("$lib/voiceActions");
    expect(actionsForVoice()).toContain("listening:stay:");
    expect(runVoiceAction("listening:stay")).toBe(true);
    expect(set).toHaveBeenLastCalledWith({ stay: true });
    expect(runVoiceAction("listening:normal")).toBe(true);
    expect(set).toHaveBeenLastCalledWith({ stay: false });
    expect(runVoiceAction("listening:forever")).toBe(false);
  });
});

describe("Jagnar's own face by voice (PLAN-ASSISTANT 7)", () => {
  it("shows, hides, floats and brings back the face", async () => {
    vi.resetModules();
    const voice: { viewAsk: { view: string; at: number } | null } = { viewAsk: null };
    vi.doMock("$lib/stores/voice.svelte", () => ({ voice }));
    vi.doMock("$lib/stores/ui.svelte", () => ({ ui: {} }));
    vi.doMock("$lib/stores/projects.svelte", () => ({ projects: { list: [] } }));
    vi.doMock("$lib/stores/masters.svelte", () => ({
      masters: { tree: [], find: () => undefined },
      displayName: () => "",
      parentOf: () => null,
    }));
    vi.doMock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
    vi.doMock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));
    const { actionsForVoice, runVoiceAction } = await import("$lib/voiceActions");
    const { meaningChoices } = await import("$lib/voiceMeaning");
    for (const view of ["show", "hide", "float", "back"]) {
      expect(actionsForVoice()).toContain(`assistant:${view}:`);
      expect(runVoiceAction(`assistant:${view}`)).toBe(true);
      expect(voice.viewAsk?.view).toBe(view);
    }
    expect(runVoiceAction("assistant:dance")).toBe(false);
    const float = meaningChoices(actionsForVoice(), false).find((c) => c.id === "app:assistant:float");
    expect(float?.says).toContain("come out of the window");
  });
});

describe("machines and plan runs by voice (A1 part 2)", () => {
  async function load(running: boolean, current: { id: string; name: string; missing?: boolean } | null) {
    vi.resetModules();
    const ui = {
      machineWanted: null as { id: string | null } | null,
      runWanted: false,
      shown: "",
      closeSettings: vi.fn(),
      show(v: string) {
        this.shown = v;
      },
    };
    const runner = { running, pause: vi.fn(), stop: vi.fn() };
    vi.doMock("$lib/stores/voice.svelte", () => ({ voice: { set: vi.fn() } }));
    vi.doMock("$lib/stores/ui.svelte", () => ({ ui }));
    vi.doMock("$lib/stores/projects.svelte", () => ({ projects: { list: current ? [current] : [], current } }));
    vi.doMock("$lib/stores/masters.svelte", () => ({
      masters: {
        tree: [{ m: { id: "vps", name: "VPS" }, depth: 1 }],
        find: (id: string) => (id === "vps" ? { id: "vps", name: "VPS" } : undefined),
        route: (id: string) => id,
      },
      displayName: (m: { name: string }) => m.name,
      parentOf: () => null,
    }));
    vi.doMock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
    vi.doMock("$lib/stores/runner.svelte", () => ({ runner }));
    const mod = await import("$lib/voiceActions");
    return { ...mod, ui, runner };
  }

  it("lists the machines and switches as the switcher does", async () => {
    const { actionsForVoice, runVoiceAction, ui } = await load(false, null);
    const list = actionsForVoice();
    expect(list).toContain("machine:this: show This PC (this computer) (shown now)");
    expect(list).toContain('machine:vps: show the machine "VPS"');
    expect(runVoiceAction("machine:vps")).toBe(true);
    expect(ui.machineWanted).toEqual({ id: "vps" });
    expect(runVoiceAction("machine:this")).toBe(true);
    expect(ui.machineWanted).toEqual({ id: null });
    expect(runVoiceAction("machine:nowhere")).toBe(false);
  });

  it("opens the run's settings to start; Start stays a click", async () => {
    const { actionsForVoice, runVoiceAction, ui, runner } = await load(false, { id: "p1", name: "Shop" });
    expect(actionsForVoice()).toContain("run:open:");
    expect(actionsForVoice()).not.toContain("run:stop");
    expect(runVoiceAction("run:stop")).toBe(false);
    expect(runVoiceAction("run:open")).toBe(true);
    expect(ui.shown).toBe("plan");
    expect(ui.runWanted).toBe(true);
    expect(runner.stop).not.toHaveBeenCalled();
  });

  it("pauses or stops a run going on, and offers no start then", async () => {
    const { actionsForVoice, runVoiceAction, runner } = await load(true, { id: "p1", name: "Shop" });
    expect(actionsForVoice()).not.toContain("run:open");
    expect(runVoiceAction("run:open")).toBe(false);
    expect(runVoiceAction("run:pause")).toBe(true);
    expect(runner.pause).toHaveBeenCalled();
    expect(runVoiceAction("run:stop")).toBe(true);
    expect(runner.stop).toHaveBeenCalled();
  });

  it("offers no run without an open project", async () => {
    const { actionsForVoice } = await load(false, null);
    expect(actionsForVoice()).not.toContain("run:");
  });
});

// Owner 2026-12-03: "read the chat" stopped after 3-4 lines with "the reply was cut off": the model saw only the
// chat's shortened preview, and spoken answers are cut at ~700 characters. Reading is now the app's own job.
describe("reading a chat reply aloud", () => {
  it("is the app's job, with which reply counted from the newest", () => {
    expect(parseReply('{"do":"read","back":1}')).toEqual({ do: "read", back: 1 });
    expect(parseReply('{"do":"read","back":2}')).toEqual({ do: "read", back: 2 });
    expect(parseReply('{"do":"read"}')).toEqual({ do: "read", back: 1 });
    expect(parseReply('{"do":"read","back":0}')).toEqual({ do: "read", back: 1 });
    expect(VOICE_SYSTEM).toContain("never say it was cut off or that you cannot read it");
  });
});

// Windows 2026-12-21 05:44: Nemotron's thinking came in the answer text before its JSON, quoting the voice's own
// rules ({"do":"end"} among them); the first "{" was in the thinking, so the whole text was spoken, ending in the raw
// JSON ("tone warm" was heard). Only the reply's "say" is spoken.
describe("thinking written before the reply", () => {
  const thought = `"Goodbye" → {"do":"end"}, may carry a tone too." Not a goodbye.
"If they are done talking or ask you to stop listening... {"do":"end"}": Not the case.
"With nothing "not said yet", go on / continue / tell me more / yes after your offer to say more is a new answer..." Not applicable.

- I'll output the JSON.
`;

  it("speaks only the last reply's say", () => {
    const raw = `${thought}{"do":"answer","tone":"warm","say":"Fair enough! I'll leave the campaign paused then."}`;
    expect(parseReply(raw)).toEqual({
      do: "answer",
      tone: "warm",
      say: "Fair enough! I'll leave the campaign paused then.",
    });
  });

  it("a reply inside a think block or a code fence is found too", () => {
    expect(parseReply('<think>maybe {"do":"end"}</think>\n```json\n{"do":"answer","say":"Hi."}\n```')).toEqual({
      do: "answer",
      say: "Hi.",
    });
  });

  it("thinking with no reply at all is never spoken as it is", () => {
    const r = parseReply(`${thought}{"do":"answer","tone":"warm","say":"Fair enough! I'll leave`);
    expect(r.do).toBe("answer");
    expect((r as { say: string }).say).toBe("Fair enough! I'll leave");
  });
});

describe("live check 2026-12-22: the reminders screen and a project opened by voice", () => {
  it("opens the Tasks and Reminders pages, and a project it opens counts as found in the talk", async () => {
    vi.resetModules();
    const voice = { knowOpened: vi.fn() };
    const ui = { openSettings: vi.fn(), closeSettings: vi.fn(), openOrganiser: vi.fn() };
    const projects = { list: [{ id: "p7", name: "fbadds", missing: false }], select: vi.fn() };
    vi.doMock("$lib/stores/voice.svelte", () => ({ voice }));
    vi.doMock("$lib/stores/ui.svelte", () => ({ ui }));
    vi.doMock("$lib/stores/projects.svelte", () => ({ projects }));
    vi.doMock("$lib/stores/masters.svelte", () => ({
      masters: { tree: [], find: () => undefined },
      displayName: () => "",
      parentOf: () => null,
    }));
    vi.doMock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
    vi.doMock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));
    const { actionsForVoice, runVoiceAction } = await import("$lib/voiceActions");
    expect(actionsForVoice()).toContain("organiser:reminders:");
    expect(actionsForVoice()).toContain("organiser:tasks:");
    expect(actionsForVoice()).not.toContain("settings:reminders");
    expect(runVoiceAction("organiser:reminders")).toBe(true);
    expect(ui.openOrganiser).toHaveBeenLastCalledWith("reminders");
    expect(runVoiceAction("organiser:tasks")).toBe(true);
    expect(ui.openOrganiser).toHaveBeenLastCalledWith("tasks");
    expect(runVoiceAction("organiser:nope")).toBe(false);
    expect(runVoiceAction("project:p7")).toBe(true);
    expect(projects.select).toHaveBeenCalledWith("p7");
    expect(voice.knowOpened).toHaveBeenCalledWith("p7", "fbadds");
  });
});

describe("acting as the chat's voice (PLAN-VOICE-HANDS 33)", () => {
  it("reads the draft replies and logs them", () => {
    expect(parseReply('{"do":"draft","text":" check sofa photos "}')).toEqual({
      do: "draft",
      text: "check sofa photos",
    });
    expect(parseReply('{"do":"draft_read"}')).toEqual({ do: "draft_read" });
    expect(parseReply('{"do":"draft_send"}')).toEqual({ do: "draft_send" });
    expect(parseReply('{"do":"voice_off"}')).toEqual({ do: "voice_off" });
    expect(loggedSaid({ do: "draft", text: "check sofa photos" })).toBe(
      "in the chat box (not sent): check sofa photos",
    );
    expect(loggedSaid({ do: "draft_send" })).toBe("sent the chat box");
  });
});
