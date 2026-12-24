import { expect, it, vi } from "vitest";

const callThisPc = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc, onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { voice, webKeptLine } = await import("./voice.svelte");

it("says what is kept of the web, and clears it on this computer", async () => {
  expect(webKeptLine({ searches: 0, pages: 0, bytes: 0 })).toBe("Nothing is kept now.");
  expect(webKeptLine({ searches: 1, pages: 1, bytes: 2000 })).toBe("Kept now: 1 search, 1 page (less than 0.1 MB).");
  expect(webKeptLine({ searches: 3, pages: 0, bytes: 0 })).toContain("3 searches, 0 pages");
  expect(webKeptLine({ searches: 0, pages: 12, bytes: 5 * 1024 * 1024 })).toContain("12 pages (5.0 MB)");
  callThisPc.mockResolvedValueOnce({ searches: 0, pages: 0, bytes: 0 });
  await expect(voice.forgetWeb()).resolves.toEqual({ searches: 0, pages: 0, bytes: 0 });
  expect(callThisPc).toHaveBeenLastCalledWith("web_store_clear");
});
