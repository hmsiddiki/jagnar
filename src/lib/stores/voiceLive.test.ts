import { beforeEach, describe, expect, it, vi } from "vitest";

const store = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (k: string) => store.get(k) ?? null,
  setItem: (k: string, v: string) => store.set(k, v),
  removeItem: (k: string) => store.delete(k),
});

const calls: { cmd: string; args: unknown }[] = [];
let failStart = "";
vi.mock("$lib/remote", async (orig) => ({
  ...(await orig<object>()),
  callThisPc: async (cmd: string, args: unknown) => {
    calls.push({ cmd, args });
    if (cmd === "live_start" && failStart) throw new Error(failStart);
    if (cmd === "live_pause") return { on: true, paused: (args as { on: boolean }).on };
    if (cmd === "live_state") return { on: false, paused: false };
    return {};
  },
}));

const { voice } = await import("./voice.svelte");
const { LIVE_NOTICE_KEY } = await import("./liveMode");
const { actionsForVoice, runVoiceAction } = await import("$lib/voiceActions");

type Ev = { ev: string; [k: string]: unknown };
const send = (e: Ev) => (voice as unknown as { handle(e: Ev): void }).handle(e);

// PLAN-LIVE-MODE step 6: live mode in the window's voice store.
describe("live mode in the window", () => {
  beforeEach(() => {
    calls.length = 0;
    failStart = "";
    localStorage.removeItem(LIVE_NOTICE_KEY);
    send({ ev: "live", state: "off", why: "stopped" });
    voice.liveNoticeAsk = false;
    voice.liveError = "";
  });

  it("shows the notice once before the first start, then starts", async () => {
    expect(await voice.startLive()).toBe(false);
    expect(voice.liveNoticeAsk).toBe(true);
    expect(calls).toEqual([]);
    expect(await voice.startLive(true)).toBe(true);
    expect(voice.liveNoticeAsk).toBe(false);
    expect(calls.map((c) => c.cmd)).toEqual(["live_start"]);
    expect(voice.live.state).toBe("connecting");
    await voice.stopLive();
    calls.length = 0;
    expect(await voice.startLive()).toBe(true);
    expect(calls.map((c) => c.cmd)).toEqual(["live_start"]);
  });

  it("starts nothing when the notice is declined", async () => {
    await voice.startLive();
    voice.declineLive();
    expect(voice.liveNoticeAsk).toBe(false);
    expect(calls).toEqual([]);
    expect(voice.live.state).toBe("off");
  });

  it("follows the core's events and adds the finished lines to the conversation", () => {
    localStorage.setItem(LIVE_NOTICE_KEY, "1");
    send({ ev: "live", state: "connecting" });
    send({ ev: "live", state: "watching" });
    expect(voice.live.state).toBe("watching");
    send({ ev: "live_heard", text: "what is on" });
    send({ ev: "live_heard", text: " my screen" });
    send({ ev: "live_said", text: "Your editor" });
    send({ ev: "live_turn" });
    const last = voice.lines.slice(-2);
    expect(last.map((l) => [l.who, l.text])).toEqual([
      ["you", "what is on my screen"],
      ["jagnar", "Your editor"],
    ]);
    send({ ev: "live", state: "off", why: "the network dropped" });
    expect(voice.live.state).toBe("off");
    expect(voice.live.why).toBe("the network dropped");
  });

  it("stops, pauses and says why a start failed", async () => {
    localStorage.setItem(LIVE_NOTICE_KEY, "1");
    send({ ev: "live", state: "watching" });
    await voice.pauseLive(true);
    expect(voice.live.paused).toBe(true);
    expect(calls.at(-1)).toEqual({ cmd: "live_pause", args: { on: true } });
    await voice.stopLive();
    expect(calls.at(-1)?.cmd).toBe("live_stop");
    expect(voice.live.state).toBe("off");
    failStart = "Live mode needs a Google AI Studio key (free): add one in Settings, Models.";
    expect(await voice.startLive()).toBe(false);
    expect(voice.live.state).toBe("off");
    expect(voice.liveError).toContain("Google AI Studio key");
  });

  it("offers live:on while off and live:off while on, as voice actions", async () => {
    localStorage.setItem(LIVE_NOTICE_KEY, "1");
    expect(actionsForVoice()).toContain("live:on:");
    expect(actionsForVoice()).not.toContain("live:off:");
    expect(runVoiceAction("live:on")).toBe(true);
    await Promise.resolve();
    expect(calls.map((c) => c.cmd)).toContain("live_start");
    send({ ev: "live", state: "watching" });
    expect(actionsForVoice()).toContain("live:off:");
    expect(runVoiceAction("live:off")).toBe(true);
    await Promise.resolve();
    expect(calls.map((c) => c.cmd)).toContain("live_stop");
    expect(runVoiceAction("live:off")).toBe(false);
    expect(runVoiceAction("live:maybe")).toBe(false);
  });
});
