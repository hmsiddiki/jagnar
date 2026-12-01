import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));

const { parseReply, spellingOf } = await import("./voice.svelte");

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
    const { actionsForVoice, runVoiceAction } = await import("$lib/voiceActions");
    expect(actionsForVoice()).toContain("listening:stay:");
    expect(runVoiceAction("listening:stay")).toBe(true);
    expect(set).toHaveBeenLastCalledWith({ stay: true });
    expect(runVoiceAction("listening:normal")).toBe(true);
    expect(set).toHaveBeenLastCalledWith({ stay: false });
    expect(runVoiceAction("listening:forever")).toBe(false);
  });
});
