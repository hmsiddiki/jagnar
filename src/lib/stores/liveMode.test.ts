import { describe, expect, it } from "vitest";
import { LIVE_OFF, liveEvent, liveLines, liveStatus, type Live } from "./liveMode";

function run(events: Record<string, unknown>[]): { live: Live; lines: { who: string; text: string }[] } {
  let live = LIVE_OFF;
  const lines: { who: string; text: string }[] = [];
  for (const e of events) {
    const r = liveEvent(live, e);
    live = r.live;
    lines.push(...r.lines);
  }
  return { live, lines };
}

describe("live mode in the window", () => {
  it("goes connecting, watching and off", () => {
    expect(run([{ ev: "live", state: "connecting" }]).live.state).toBe("connecting");
    const w = run([
      { ev: "live", state: "connecting" },
      { ev: "live", state: "watching" },
    ]).live;
    expect(liveStatus(w)).toBe("Live: watching your screen");
    const off = run([
      { ev: "live", state: "watching" },
      { ev: "live", state: "off", why: "stopped" },
    ]).live;
    expect(off).toEqual(LIVE_OFF);
    const dropped = run([{ ev: "live", state: "off", why: "Gemini Live refused: quota" }]).live;
    expect(liveStatus(dropped)).toBe("Live mode ended: Gemini Live refused: quota");
  });

  it("joins transcript pieces into one line per speaker", () => {
    const { lines, live } = run([
      { ev: "live", state: "watching" },
      { ev: "live_heard", text: "What is" },
      { ev: "live_heard", text: " on my screen" },
      { ev: "live_heard", text: "?" },
      { ev: "live_said", text: "Your mail" },
      { ev: "live_said", text: "is open." },
      { ev: "live_turn" },
      { ev: "live_heard", text: "thanks" },
    ]);
    expect(lines).toEqual([
      { who: "you", text: "What is on my screen?" },
      { who: "jagnar", text: "Your mail is open." },
    ]);
    expect(live.you).toBe("thanks");
    // What was left is kept when it ends.
    expect(liveEvent(live, { ev: "live", state: "off" }).lines).toEqual([{ who: "you", text: "thanks" }]);
  });

  it("shows the screen worker's question until the user speaks", () => {
    let live = run([
      { ev: "live", state: "watching" },
      { ev: "live_job_asks", text: "Send it?" },
    ]).live;
    expect(liveStatus(live)).toBe("Live: waiting for your answer: Send it?");
    live = liveEvent(live, { ev: "live_heard", text: "yes" }).live;
    expect(live.asks).toBe("");
    expect(liveStatus({ ...live, paused: true })).toBe("Live: listening (screen paused)");
  });

  it("leaves other events alone", () => {
    const l = { ...LIVE_OFF, you: "x" };
    expect(liveEvent(l, { ev: "level", v: 1 })).toEqual({ live: l, lines: [] });
  });

  it("shows the words of the turn so far beside the finished lines", () => {
    const done = [{ who: "you" as const, text: "tell me a story", at: 1 }];
    const { live } = run([
      { ev: "live", state: "watching" },
      { ev: "live_said", text: "Once upon" },
      { ev: "live_said", text: " a time" },
    ]);
    expect(liveLines(done, live, 5)).toEqual([...done, { who: "jagnar", text: "Once upon a time", at: 5 }]);
    expect(liveLines(done, { ...live, jagnar: "" })).toBe(done);
    expect(liveLines(done, LIVE_OFF)).toBe(done);
  });
});
