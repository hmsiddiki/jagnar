import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
let shown: string | null = null;
vi.mock("$lib/remote", async (orig) => ({ ...(await orig<object>()), shownMachine: () => shown }));

const { api } = await import("$lib/api");
const { runner } = await import("./runner.svelte");

describe("what earlier runs taught (PLAN-LIVE-VIEW step 5)", () => {
  let reads: ReturnType<typeof vi.spyOn>;
  beforeEach(() => {
    vi.useFakeTimers();
    reads = vi.spyOn(api.runs, "listAll").mockResolvedValue([]);
  });
  afterEach(() => {
    vi.useRealTimers();
    reads.mockRestore();
  });

  it("is read once per machine for a few minutes, then again", async () => {
    shown = "m-kept";
    await runner.learnedStats();
    await runner.learnedStats();
    expect(reads).toHaveBeenCalledTimes(1);
    // Another machine on screen has its own.
    shown = "m-other";
    await runner.learnedStats();
    expect(reads).toHaveBeenCalledTimes(2);
    shown = "m-kept";
    vi.advanceTimersByTime(5 * 60_000 + 1);
    await runner.learnedStats();
    expect(reads).toHaveBeenCalledTimes(3);
  });

  it("a failed read is not kept", async () => {
    shown = "m-failed";
    reads.mockRejectedValueOnce("gone");
    await runner.learnedStats();
    await runner.learnedStats();
    expect(reads).toHaveBeenCalledTimes(2);
  });
});
