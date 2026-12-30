import { afterEach, describe, expect, it, vi } from "vitest";

const { callThisPc } = vi.hoisted(() => ({ callThisPc: vi.fn() }));
vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc, onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { voice } = await import("./voice.svelte");

// Zorin 2026-12-30: "Thinking…" stayed under the switch in Settings, Voice until the voice was turned off and on. A turn
// that ends saying nothing ("close it", an ignored line) never told the helper, which waits up to ten minutes for an
// answer after it heard the user.
describe("a turn that says nothing ends", () => {
  afterEach(() => {
    vi.useRealTimers();
    callThisPc.mockReset();
  });

  it("still waiting a moment after the turn: the helper is told the turn is over, with nothing said", async () => {
    vi.useFakeTimers();
    callThisPc.mockResolvedValue(null);
    voice.turn = 7;
    voice.state = "waiting";
    voice.settleTurn(7);
    await vi.advanceTimersByTimeAsync(3500);
    expect(callThisPc).toHaveBeenCalledWith("voice_speak", expect.objectContaining({ text: "", id: "t7-end" }));
  });

  it("speaking, or a newer turn, is left alone", async () => {
    vi.useFakeTimers();
    voice.turn = 8;
    voice.state = "speaking";
    voice.settleTurn(8);
    voice.state = "waiting";
    voice.turn = 9;
    voice.settleTurn(8);
    await vi.advanceTimersByTimeAsync(3500);
    expect(callThisPc).not.toHaveBeenCalled();
  });
});
