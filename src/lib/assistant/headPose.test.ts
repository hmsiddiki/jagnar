import { describe, expect, it } from "vitest";
import { HeadPose, headPoint, headWeight, type PoseInput } from "./headPose";

const quiet: PoseInput = { state: "idle", voice: 0, heard: 0, thinking: false };

/** Runs the pose at 60 frames a second; `input` gives the input for a time. */
function run(p: HeadPose, from: number, secs: number, input: (t: number) => PoseInput): number[] {
  const pitches: number[] = [];
  for (let i = 1; i <= Math.round(secs * 60); i++) {
    const t = from + i / 60;
    p.step(t, 1 / 60, input(t));
    pitches.push(p.pitch);
  }
  return pitches;
}

describe("head pose", () => {
  it("stays completely still while idle", () => {
    const p = new HeadPose();
    run(p, 0, 3, () => quiet);
    expect(p.yaw).toBe(0);
    expect(p.pitch).toBe(0);
    expect(p.roll).toBe(0);
    expect(p.moving).toBe(false);
  });

  it("nods on a stress in its own voice and comes back", () => {
    const p = new HeadPose();
    // a steady low voice, then a loud syllable
    run(p, 0, 1, () => ({ ...quiet, state: "talk", voice: 0.1 }));
    const before = p.pitch;
    const after = run(p, 1, 0.3, () => ({ ...quiet, state: "talk", voice: 0.9 }));
    expect(Math.max(...after) - before).toBeGreaterThan(0.03); // a dip of a few degrees
    expect(Math.max(...after)).toBeLessThan(0.15); // never a big swing
  });

  it("dips at the end of a sentence", () => {
    const p = new HeadPose();
    run(p, 0, 1.2, (t) => ({ ...quiet, state: "talk", voice: 0.3 + 0.02 * Math.sin(t * 40) }));
    const base = p.pitch;
    const end = run(p, 1.2, 0.6, () => ({ ...quiet, state: "talk", voice: 0 }));
    expect(Math.max(...end) - base).toBeGreaterThan(0.02);
  });

  it("tilts and leans in while listening, nods once when the user pauses", () => {
    const p = new HeadPose();
    run(p, 0, 1.5, () => ({ ...quiet, state: "listen", heard: 0.5 }));
    expect(p.roll).toBeGreaterThan(0.03);
    const lean = p.pitch;
    const pause = run(p, 1.5, 1, () => ({ ...quiet, state: "listen", heard: 0 }));
    expect(Math.max(...pause) - lean).toBeGreaterThan(0.02);
    // no second nod soon after
    const later = run(p, 2.5, 1, () => ({ ...quiet, state: "listen", heard: 0 }));
    expect(Math.max(...later)).toBeLessThan(Math.max(...pause));
  });

  it("glances up while thinking and settles back when idle", () => {
    const p = new HeadPose();
    run(p, 0, 2, () => ({ ...quiet, thinking: true }));
    expect(p.pitch).toBeLessThan(-0.03);
    run(p, 2, 6, () => quiet);
    expect(p.moving).toBe(false);
  });

  it("does not move at all with amount 0 (reduced motion)", () => {
    const p = new HeadPose();
    p.amount = 0;
    run(p, 0, 2, () => ({ ...quiet, state: "talk", voice: 0.9 }));
    expect(p.moving).toBe(false);
  });
});

describe("head point", () => {
  it("leaves the face where it is at rest", () => {
    for (const [u, v] of [
      [0, 0],
      [-0.2, -0.3],
      [0.1, 0.4],
    ])
      expect(headPoint(u, v, 0, 0, 0).map((n) => +n.toFixed(9))).toEqual([u, v]);
  });

  it("moves the snout more than the outline when the head turns", () => {
    const snout = headPoint(0, 0.06, 0.08, 0, 0)[0] - 0;
    const edge = headPoint(0.28, -0.08, 0.08, 0, 0)[0] - 0.28;
    expect(snout).toBeGreaterThan(0);
    expect(Math.abs(snout)).toBeGreaterThan(Math.abs(edge));
  });

  it("moves the snout down on a nod and keeps the shoulders still", () => {
    expect(headPoint(0, 0.06, 0, 0.08, 0)[1]).toBeGreaterThan(0.06);
    expect(headWeight(0.45)).toBe(0);
    expect(headPoint(0.3, 0.45, 0.1, 0.1, 0.1)).toEqual([0.3, 0.45]);
  });
});
