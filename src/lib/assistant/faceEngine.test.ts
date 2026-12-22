import { describe, expect, it } from "vitest";
import {
  CALM_FRAME_MS,
  drawFrame,
  FaceEngine,
  FINISH_SECONDS,
  breath,
  faceStateFor,
  PLAIN_FRAME_MS,
  type FaceShape,
} from "./faceEngine";

/** A small round head: opaque, mid-bright pixels inside a circle, transparent outside. */
function headShape(n = 40): FaceShape {
  const light = new Uint8ClampedArray(n * n * 4);
  for (let y = 0; y < n; y++)
    for (let x = 0; x < n; x++) {
      const k = (y * n + x) * 4,
        inside = Math.hypot(x - n / 2, y - n / 2) < n * 0.35;
      light.set([200, 150, 60, inside ? 255 : 0], k);
    }
  return { n, light, alpha: light };
}

/** A fixed random series, so every run is the same. */
function seeded(): () => number {
  let s = 7;
  return () => ((s = (s * 16807) % 2147483647) - 1) / 2147483646;
}

/** Runs the engine at 60 frames a second from `from` for `secs` seconds; returns the time reached. */
function run(e: FaceEngine, from: number, secs: number, voice = 0): number {
  let t = from;
  for (let i = 0; i < Math.round(secs * 60); i++) e.step((t += 1 / 60), voice);
  return t;
}

describe("face states", () => {
  it("maps the voice modes and a plan run to face states", () => {
    expect(faceStateFor("speaking", false)).toBe("talk");
    expect(faceStateFor("listening", true)).toBe("listen");
    expect(faceStateFor("working", false)).toBe("task");
    expect(faceStateFor("idle", true)).toBe("task");
    expect(faceStateFor("waiting", false)).toBe("idle");
    expect(faceStateFor("off", false)).toBe("idle");
    expect(faceStateFor("muted", false)).toBe("idle");
  });

  it("idle is completely still with steady dim eyes", () => {
    const e = new FaceEngine(seeded());
    e.build(headShape(), 1 / 20);
    let t = run(e, 0, 3);
    const eyes = [...e.eyeS],
      body = e.body(t);
    t = run(e, t, 2);
    expect(e.body(t)).toEqual(body);
    expect(body.map((v) => v + 0)).toEqual([1, 1, 0]);
    expect(e.eyeS[0]).toBeCloseTo(0.45, 3);
    expect(e.eyeS[1]).toBeCloseTo(eyes[1], 3);
  });

  it("talking breathes and the eyes glow unevenly", () => {
    const e = new FaceEngine(seeded());
    e.build(headShape(), 1 / 20);
    e.want("talk");
    let t = run(e, 0, 3, 0.5);
    const sizes: number[] = [];
    let uneven = 0;
    for (let i = 0; i < 300; i++) {
      t = run(e, t, 1 / 60, 0.5);
      sizes.push(e.body(t)[1]);
      uneven = Math.max(uneven, Math.abs(e.eyeS[0] - e.eyeS[1]));
    }
    expect(Math.max(...sizes) - Math.min(...sizes)).toBeGreaterThan(0.015);
    expect(uneven).toBeGreaterThan(0.05);
    expect(e.voice).toBe(0.5);
  });

  it("listening comes a little closer and holds there (zoom in only)", () => {
    const e = new FaceEngine(seeded());
    e.build(headShape(), 1 / 20);
    e.want("listen");
    let t = run(e, 0, 4);
    const near: number[] = [];
    for (let i = 0; i < 120; i++) near.push(e.body((t = run(e, t, 1 / 60)))[0]);
    for (const n of near) expect(n).toBeGreaterThanOrEqual(1.06);
    expect(Math.max(...near) - Math.min(...near)).toBeLessThan(0.002);
  });

  it("changes between states smoothly, never jumping", () => {
    const e = new FaceEngine(seeded());
    e.build(headShape(), 1 / 20);
    e.want("listen");
    let t = run(e, 0, 3);
    e.want("talk");
    let prev = e.body(t)[0];
    for (let i = 0; i < 180; i++) {
      t = run(e, t, 1 / 60, 0.8);
      const now = e.body(t)[0];
      expect(Math.abs(now - prev)).toBeLessThan(0.005);
      prev = now;
    }
  });

  it("a task makes the orb; leaving it plays the finish, then the wanted state", () => {
    const e = new FaceEngine(seeded());
    e.build(headShape(), 1 / 20);
    let t = run(e, 0, 1);
    e.want("task");
    expect(e.form).toBe("core");
    t = run(e, t, 2);
    expect(e.form).toBe("orb");
    expect(e.picA).toBe(0);
    e.want("talk");
    expect(e.shown).toBe("finish");
    expect(e.form).toBe("point");
    t = run(e, t, 0.75);
    expect(e.form).toBe("bang");
    e.want("listen"); // a new wish during the finish is kept for after it
    t = run(e, t, FINISH_SECONDS);
    expect(e.shown).toBe("listen");
    t = run(e, t, 1);
    expect(e.picA).toBe(1);
  });

  it("the digits come back to the face after the bang", () => {
    const e = new FaceEngine(seeded());
    e.build(headShape(), 1 / 20);
    let t = run(e, 0, 0.5);
    e.want("task");
    t = run(e, t, 3);
    e.want("idle");
    run(e, t, FINISH_SECONDS + 2);
    let err = 0;
    for (const p of e.digits) err += Math.hypot(p.x - p.fx, p.y - p.fy);
    expect(e.digits.length).toBeGreaterThan(50);
    expect(err / e.digits.length).toBeLessThan(0.01);
  });

  it("breathing takes 4.2 s, in faster than out", () => {
    expect(breath(0)).toBe(0);
    expect(breath(4.2 * 0.4)).toBeCloseTo(1, 5);
    expect(breath(4.2 * 0.7)).toBeGreaterThan(0.2);
    expect(breath(4.2)).toBeCloseTo(0, 5);
  });
});

describe("orb only (small places)", () => {
  /** The digits' mean distance from the centre. */
  const radius = (e: FaceEngine) => e.digits.reduce((a, p) => a + Math.hypot(p.x, p.y, p.z), 0) / e.digits.length;
  function orb(): FaceEngine {
    const e = new FaceEngine(seeded());
    e.orbOnly = true;
    e.build(headShape(), 1 / 20);
    return e;
  }

  it("never shows the picture, in any state", () => {
    const e = orb();
    let t = 0;
    for (const s of ["idle", "talk", "listen", "task", "idle"] as const) {
      e.want(s);
      t = run(e, t, 1.5, 0.5);
      expect(e.form === "orb" || e.form === "point" || e.form === "bang").toBe(true);
      expect(e.picA).toBe(0);
    }
  });

  it("listening comes a little closer and talking swells with the voice", () => {
    const e = orb();
    let t = run(e, 0, 4);
    const idle = radius(e);
    e.want("listen");
    t = run(e, t, 4);
    expect(radius(e)).toBeGreaterThan(idle * 1.04);
    e.want("talk");
    t = run(e, t, 3, 0);
    const quiet = radius(e);
    t = run(e, t, 1, 1);
    expect(radius(e)).toBeGreaterThan(quiet * 1.04);
  });

  it("idle is calm: the orb hardly moves from frame to frame", () => {
    const e = orb();
    run(e, 0, 5);
    const before = e.digits.map((p) => [p.x, p.y]);
    run(e, 5, 1 / 60);
    const moved =
      e.digits.reduce((a, p, i) => a + Math.hypot(p.x - before[i][0], p.y - before[i][1]), 0) / e.digits.length;
    expect(moved).toBeLessThan(0.002);
  });

  it("a finished task bangs and settles back into the orb, then the wanted state", () => {
    const e = orb();
    let t = run(e, 0, 1);
    e.want("task");
    t = run(e, t, 3);
    e.want("listen");
    expect(e.form).toBe("point");
    t = run(e, t, 0.75);
    expect(e.form).toBe("bang");
    t = run(e, t, FINISH_SECONDS);
    expect(e.shown).toBe("listen");
    expect(e.form).toBe("orb");
    run(e, t, 2);
    expect(radius(e)).toBeGreaterThan(0.25);
    expect(radius(e)).toBeLessThan(0.45);
  });
});

describe("the idle face draws about 20 frames a second", () => {
  it("skips screen frames while calm, and draws every one while something happens", () => {
    // A 144 Hz screen: a frame every 6.9 ms.
    let drawnAt = 0,
      calmDrawn = 0,
      busyDrawn = 0;
    for (let i = 1; i <= 144; i++) {
      const ms = i * (1000 / 144);
      if (drawFrame(true, ms, drawnAt)) {
        drawnAt = ms;
        calmDrawn++;
      }
      if (drawFrame(false, ms, 0)) busyDrawn++;
    }
    expect(calmDrawn).toBeGreaterThanOrEqual(18);
    expect(calmDrawn).toBeLessThanOrEqual(21);
    expect(busyDrawn).toBe(144);
    expect(CALM_FRAME_MS).toBeLessThanOrEqual(50);
  });
});

describe("the face costs nothing while it rests (owner 2026-12-21)", () => {
  it("the idle face settles, so nothing more is drawn; talking never settles", () => {
    const e = new FaceEngine(seeded());
    e.build(headShape(), 1 / 20);
    let t = run(e, 0, 4);
    expect(e.settled).toBe(true);
    const heads = e.columns.map((c) => c.head);
    t = run(e, t, 1);
    expect(e.columns.map((c) => c.head)).toEqual(heads); // the rain has stopped
    e.want("talk");
    run(e, t, 2, 0.5);
    expect(e.settled).toBe(false);
  });

  it("the sidebar face does not breathe while talking, but still listens, talks and makes the orb", () => {
    const e = new FaceEngine(seeded());
    e.breathes = false;
    e.build(headShape(), 1 / 12);
    e.want("talk");
    let t = run(e, 0, 3, 0.6);
    const sizes = new Set<string>();
    for (let i = 0; i < 120; i++) {
      t = run(e, t, 1 / 30, 0.6);
      sizes.add(
        e
          .body(t)
          .map((v) => v.toFixed(4))
          .join(),
      );
    }
    expect([...sizes]).toEqual(["1.0000,1.0000,0.0000"]); // no breath
    expect(e.voice).toBeGreaterThan(0.5); // the jaw still moves with the voice
    e.want("listen");
    t = run(e, t, 3);
    expect(e.body(t)[0]).toBeGreaterThan(1.05); // listening still comes closer
    e.want("task");
    run(e, t, 2);
    expect(e.form).toBe("orb");
  });

  it("a plain face only lives in its eyes: no orb, no jaw, no rain, still while idle or working", () => {
    const e = new FaceEngine(seeded());
    e.plain = true;
    e.build(headShape(), 1 / 12);
    let t = run(e, 0, 3);
    expect(e.settled).toBe(true);
    const idleEyes = e.eyeS[0];
    const heads = e.columns.map((c) => c.head);
    e.want("talk");
    t = run(e, t, 2, 0.8);
    expect(e.form).toBe("face");
    expect(e.body(t).map((v) => v + 0)).toEqual([1, 1, 0]);
    expect(e.digits.every((p) => p.y === p.fy)).toBe(true); // no jaw
    expect(e.columns.map((c) => c.head)).toEqual(heads); // no rain
    expect(e.eyeS[0]).toBeGreaterThan(idleEyes); // the eyes glow with the voice
    expect(e.settled).toBe(false); // talking eyes flicker
    e.want("listen");
    t = run(e, t, 2);
    expect(e.body(t)[0]).toBe(1); // does not come closer
    e.want("task");
    t = run(e, t, 3);
    expect(e.form).toBe("face"); // no orb
    expect(e.settled).toBe(true); // working: steady eyes, nothing to draw
    e.want("idle");
    run(e, t, 3);
    expect(e.shown).toBe("idle"); // no finish without an orb
    expect(e.settled).toBe(true);
  });

  it("the plain face's frames come 10 a second", () => {
    let drawnAt = 0,
      n = 0;
    for (let i = 1; i <= 144; i++) {
      const ms = i * (1000 / 144);
      if (drawFrame(true, ms, drawnAt, PLAIN_FRAME_MS)) {
        drawnAt = ms;
        n++;
      }
    }
    expect(n).toBeGreaterThanOrEqual(9);
    expect(n).toBeLessThanOrEqual(11);
  });
});
