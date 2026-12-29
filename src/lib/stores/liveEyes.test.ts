import { beforeEach, describe, expect, it, vi } from "vitest";

const store = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (k: string) => store.get(k) ?? null,
  setItem: (k: string, v: string) => store.set(k, v),
  removeItem: (k: string) => store.delete(k),
});

const calls: { cmd: string; args: Record<string, unknown> }[] = [];
let hasKey = true;
vi.mock("$lib/remote", async (orig) => ({
  ...(await orig<object>()),
  callThisPc: async (cmd: string, args: Record<string, unknown>) => {
    calls.push({ cmd, args });
    if (cmd === "model_key_has") return hasKey;
    return { id: "do1", goal: "g", state: "working", steps: 0 };
  },
}));

const { voice } = await import("./voice.svelte");
const { liveEyes, LIVE_NOTICE_KEY } = await import("./liveEyes");
const { settings } = await import("./settings.svelte");

const sent = () => calls.filter((c) => c.cmd === "voice_do").at(-1)!.args;

// PLAN-LIVE-MODE step 14: screen jobs see through Gemini Live, and the free key's one-time notice.
describe("Gemini Live as the eyes of screen jobs", () => {
  beforeEach(() => {
    calls.length = 0;
    hasKey = true;
    store.clear();
    voice.liveNotice = false;
    voice.have = { claude: false };
    settings.value.screenLiveEyes = true;
    settings.value.brain.providers.find((p) => p.id === "gemini")!.plan = undefined;
  });

  it("is chosen only with the setting on, a key and the automatic reader", () => {
    expect(liveEyes(true, true, "auto")).toBe(true);
    expect(liveEyes(false, true, "auto")).toBe(false);
    expect(liveEyes(true, false, "auto")).toBe(false);
    expect(liveEyes(true, true, "claude")).toBe(false);
  });

  it("starts a screen job with live, and without it when off or with no key", async () => {
    await voice.doOnScreen("open the site", "", "");
    expect(sent().live).toBe(true);
    hasKey = false;
    await voice.doOnScreen("open the site", "", "");
    expect(sent()).not.toHaveProperty("live");
    hasKey = true;
    settings.value.screenLiveEyes = false;
    await voice.doOnScreen("open the site", "", "");
    expect(sent()).not.toHaveProperty("live");
  });

  it("says the notice once, with the first such job on a free key", async () => {
    await voice.doOnScreen("first", "", "");
    expect(voice.liveNotice).toBe(true);
    voice.closeLiveNotice();
    expect(store.get(LIVE_NOTICE_KEY)).toBe("1");
    await voice.doOnScreen("second", "", "");
    expect(voice.liveNotice).toBe(false);
  });

  it("says nothing on a paid key or for a job Live does not see", async () => {
    await voice.doOnScreen("read by claude", "", "claude:sonnet");
    expect(voice.liveNotice).toBe(false);
    settings.value.brain.providers.find((p) => p.id === "gemini")!.plan = "paid";
    await voice.doOnScreen("paid", "", "");
    expect(sent().live).toBe(true);
    expect(voice.liveNotice).toBe(false);
  });
});
