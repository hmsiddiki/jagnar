import { afterEach, describe, expect, it, vi } from "vitest";

const answers: unknown[] = [];
vi.mock("$lib/remote", () => ({ shownMachine: () => "" }));
vi.mock("$lib/api", () => ({
  api: { agent: { claudeModels: vi.fn(async () => answers[0] ?? null) } },
}));

import { claudeModelsStore, REREAD_MS } from "./claudeModels.svelte";
import { claudeModels } from "$lib/agents/claudeModelsState.svelte";

const answer = (id: string) => ({ source: "claude-code", version: "2.1.358", askedAt: 1, models: [{ value: "opus", id }] });

afterEach(() => vi.useRealTimers());

describe("claudeModelsStore", () => {
  it("an open window reads the kept answer again every hour and shows a model that came meanwhile", async () => {
    vi.useFakeTimers();
    answers[0] = answer("claude-opus-5-5");
    await claudeModelsStore.load();
    expect(claudeModels.current?.map((m) => m.id)).toEqual(["claude-opus-5-5"]);
    answers[0] = answer("claude-opus-5-6");
    await vi.advanceTimersByTimeAsync(REREAD_MS);
    expect(claudeModels.current?.map((m) => m.id)).toEqual(["claude-opus-5-6"]);
  });
});
