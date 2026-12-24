import { expect, it, vi } from "vitest";

const callThisPc = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc, onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { voice } = await import("./voice.svelte");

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
