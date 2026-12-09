import { describe, expect, it, vi } from "vitest";

const kept = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (k: string) => kept.get(k) ?? null,
  setItem: (k: string, v: string) => kept.set(k, v),
});

const { SIZES, NORMAL, readSize, stepSize } = await import("./chatTextSize.svelte");

describe("chat text size (step 54)", () => {
  it("steps one size at a time and stops at the smallest and the biggest", () => {
    expect(stepSize(NORMAL, 1)).toBe(1.1);
    expect(stepSize(NORMAL, -1)).toBe(0.9);
    expect(stepSize(SIZES[0], -1)).toBe(SIZES[0]);
    expect(stepSize(SIZES[SIZES.length - 1], 1)).toBe(SIZES[SIZES.length - 1]);
  });

  it("reads a kept value as the nearest size and anything unreadable as normal", () => {
    expect(readSize("1.2")).toBe(1.2);
    expect(readSize("1.18")).toBe(1.2);
    expect(readSize("9")).toBe(SIZES[SIZES.length - 1]);
    expect(readSize(null)).toBe(NORMAL);
    expect(readSize("big")).toBe(NORMAL);
  });

  it("is kept by this device and read back on the next start", async () => {
    kept.clear();
    const { chatTextSize } = await import("./chatTextSize.svelte");
    expect(chatTextSize.value).toBe(NORMAL);
    chatTextSize.step(1);
    chatTextSize.step(1);
    expect(chatTextSize.value).toBe(1.2);
    expect(kept.get("jagnar.chatTextSize")).toBe("1.2");
    vi.resetModules();
    const again = await import("./chatTextSize.svelte");
    expect(again.chatTextSize.value).toBe(1.2);
    for (let i = 0; i < 20; i++) again.chatTextSize.step(-1);
    expect(again.chatTextSize.smallest).toBe(true);
    expect(again.chatTextSize.value).toBe(SIZES[0]);
  });
});
