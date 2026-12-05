import { describe, expect, it } from "vitest";
import { applyPlan, defaultPicks, stepResult, type CheckAdvice } from "./voiceCheck";

const laptop: CheckAdvice[] = [
  { what: "mic_level", value: { change_db: -15 }, system: true, optional: false, say: "too loud" },
  { what: "noise", value: "strong", system: false, optional: false, say: "noisy" },
  { what: "barge_in", value: "any", system: false, optional: true, say: "any word may stop me" },
  { what: "tell", value: null, system: false, optional: false, say: "closer" },
];

describe("voice check", () => {
  it("picks every change but the optional offers", () => {
    expect([...defaultPicks(laptop)]).toEqual([0, 1]);
  });

  it("applies Jagnar's own settings and the system level change separately", () => {
    expect(applyPlan(laptop, defaultPicks(laptop))).toEqual({ values: { noise: "strong" }, changeDb: -15 });
    // The system level left unticked: only Jagnar's own settings change.
    expect(applyPlan(laptop, new Set([1, 2]))).toEqual({
      values: { noise: "strong", barge_in: "any" },
      changeDb: null,
    });
    expect(applyPlan(laptop, new Set())).toEqual({ values: {}, changeDb: null });
  });

  it("says each step's result in words", () => {
    // This PC (2026-12-05): the AMD array gates the room itself, a clear voice.
    expect(stepResult("quiet", { room_db: -94, gated: 0.95 }, "")).toContain("cleans the room itself");
    expect(stepResult("quiet", { room_db: -60, gated: 0 }, "")).toBe("Your room: quiet.");
    expect(stepResult("voice", { voice_peak_db: -12, voice_db: -29, clipped: 0, wake: true }, "Hey Jagnar")).toBe(
      'Your voice: clear. I heard: "Hey Jagnar".',
    );
    // The laptop before its fix: cut off.
    expect(stepResult("voice", { voice_peak_db: 0, clipped: 0.02 }, "")).toContain("too loud");
    expect(stepResult("voice", { voice_peak_db: -12, voice_db: -29, clipped: 0, wake: false }, "")).toContain(
      'did not catch "Hey Jagnar"',
    );
    expect(stepResult("echo", { echo_db: -30, echo_left_db: -62, echo_fired: false }, "")).toContain("32 dB");
    expect(stepResult("echo", { echo_fired: true }, "")).toContain("still heard");
    expect(stepResult("talk_over", { over_heard: true }, "Wait, what time is it?")).toContain("I heard you");
    expect(stepResult("talk_over", { over_heard: false }, "")).toContain("did not hear you");
  });
});
