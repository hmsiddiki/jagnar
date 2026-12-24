import { expect, it, vi } from "vitest";

const callThisPc = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc, onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { loggedSaid, parseReply, voice } = await import("./voice.svelte");

it("gives the voice the short answer of a free model, and the results when there is none (PLAN-SEARCH 5)", async () => {
  callThisPc.mockResolvedValueOnce({ text: "1. T: snippet", count: 1, answerSpoken: "40 taka. (From: a.org)" });
  await expect(voice.search("bridge toll", "", true, "What does the bridge cost now?")).resolves.toEqual({
    facts: "40 taka. (From: a.org)",
    count: 1,
  });
  expect(callThisPc).toHaveBeenLastCalledWith("voice_search", {
    query: "bridge toll",
    weather: "",
    news: true,
    answer: "spoken",
    question: "What does the bridge cost now?",
  });
  callThisPc.mockResolvedValueOnce({ text: "1. T: snippet", count: 1, answerSpoken: null });
  await expect(voice.search("bridge toll")).resolves.toEqual({ facts: "1. T: snippet", count: 1 });
});

it("researches in the background, one at a time, tells what it does, and can be stopped (PLAN-SEARCH 6)", async () => {
  callThisPc
    .mockResolvedValueOnce({ id: "r1", state: "working", note: "Planning the searches" })
    .mockImplementationOnce(async () => {
      expect(voice.researching).toEqual({ id: "r1", question: "why?", note: "Planning the searches" });
      await expect(voice.research("another", "/p")).rejects.toThrow("still researching");
      return { id: "r1", state: "done", note: "", path: "/p/research/why.md", short: "Because." };
    });
  await expect(voice.research("why?", "/p", 1)).resolves.toMatchObject({ state: "done", short: "Because." });
  expect(callThisPc).toHaveBeenLastCalledWith("web_research_status", { id: "r1" });
  expect(voice.researching).toBeNull();
  await expect(voice.stopResearch()).resolves.toBe(false);

  callThisPc.mockResolvedValueOnce({ id: "r2", state: "working", note: "" }).mockImplementationOnce(async () => {
    callThisPc.mockResolvedValueOnce({ id: "r2", state: "stopped" });
    await expect(voice.stopResearch()).resolves.toBe(true);
    expect(callThisPc).toHaveBeenLastCalledWith("web_research_stop", { id: "r2" });
    return { id: "r2", state: "stopped", note: "" };
  });
  await expect(voice.research("two", "/p", 1)).resolves.toMatchObject({ state: "stopped" });
  // One that cannot begin leaves the voice free for the next.
  callThisPc.mockRejectedValueOnce(new Error("needs a free model"));
  await expect(voice.research("three", "/p", 1)).rejects.toThrow("free model");
  expect(voice.researching).toBeNull();
});

it("reads the model's ask for a research", () => {
  expect(parseReply('{"do":"research","question":" compare solar pumps "}')).toEqual({
    do: "research",
    question: "compare solar pumps",
  });
  expect(parseReply('{"do":"research_stop"}')).toEqual({ do: "research_stop" });
  expect(loggedSaid({ do: "research", question: "q" })).toBe("research: q");
});
