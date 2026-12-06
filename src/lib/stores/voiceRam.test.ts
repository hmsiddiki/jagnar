import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { listenerSuggestion } = await import("./voice.svelte");

describe("RAM: the listener suggested by the computer's memory", () => {
  it("suggests online listening on small machines, Simple on middle ones, Extended on big ones", () => {
    expect(listenerSuggestion(4).listener).toBe("online");
    expect(listenerSuggestion(4).why).toContain("saves about 700 MB");
    expect(listenerSuggestion(8).listener).toBe("simple");
    expect(listenerSuggestion(15.4).listener).toBe("simple");
    expect(listenerSuggestion(16).listener).toBe("extended");
    expect(listenerSuggestion(64).why).toContain("64 GB here");
  });

  it("says nothing when the memory is unknown", () => {
    expect(listenerSuggestion(0)).toEqual({ listener: "extended", why: "" });
  });
});
