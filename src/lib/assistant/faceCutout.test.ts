import { describe, expect, it } from "vitest";
// @ts-expect-error no @types/node in this project
import { readFileSync } from "node:fs";
// @ts-expect-error no @types/node in this project
import { inflateSync } from "node:zlib";
import { cutOut, edgeLevel, frameFor, mirrorMatch, type Pixels } from "./faceCutout";
import { DEFAULT_PROFILE, parseProfile, profileFromTaps } from "./faceProfile";

/** Reads an 8-bit RGBA, non-interlaced PNG (face a's format). */
function readPng(path: string): Pixels {
  const b: Uint8Array = readFileSync(path);
  const u32 = (o: number) => ((b[o] << 24) | (b[o + 1] << 16) | (b[o + 2] << 8) | b[o + 3]) >>> 0;
  let o = 8,
    width = 0,
    height = 0;
  const idat: Uint8Array[] = [];
  while (o < b.length) {
    const len = u32(o),
      type = String.fromCharCode(b[o + 4], b[o + 5], b[o + 6], b[o + 7]);
    const body = b.subarray(o + 8, o + 8 + len);
    if (type === "IHDR") {
      width = u32(o + 8);
      height = u32(o + 12);
      expect([body[8], body[9], body[12]]).toEqual([8, 6, 0]);
    } else if (type === "IDAT") idat.push(body);
    o += 12 + len;
  }
  const all = new Uint8Array(idat.reduce((n, c) => n + c.length, 0));
  idat.reduce((at, c) => (all.set(c, at), at + c.length), 0);
  const raw: Uint8Array = inflateSync(all);
  const stride = width * 4,
    data = new Uint8ClampedArray(stride * height);
  for (let y = 0; y < height; y++) {
    const f = raw[y * (stride + 1)],
      src = y * (stride + 1) + 1;
    for (let x = 0; x < stride; x++) {
      const a = x >= 4 ? data[y * stride + x - 4] : 0,
        up = y ? data[(y - 1) * stride + x] : 0,
        c = x >= 4 && y ? data[(y - 1) * stride + x - 4] : 0;
      let pr = 0;
      if (f === 1) pr = a;
      else if (f === 2) pr = up;
      else if (f === 3) pr = (a + up) >> 1;
      else if (f === 4) {
        const p = a + up - c,
          pa = Math.abs(p - a),
          pb = Math.abs(p - up),
          pc = Math.abs(p - c);
        pr = pa <= pb && pa <= pc ? a : pb <= pc ? up : c;
      }
      data[y * stride + x] = (raw[src + x] + pr) & 255;
    }
  }
  return { width, height, data };
}

/** The picture laid on a plain background of grey level `bg`, with a margin all round (as Gemini would make it). */
function onBackground(p: Pixels, bg: number, margin: number): Pixels {
  const W = p.width + margin * 2,
    H = p.height + margin * 2,
    data = new Uint8ClampedArray(W * H * 4);
  for (let i = 0; i < W * H; i++) data.set([bg, bg, bg, 255], i * 4);
  for (let y = 0; y < p.height; y++)
    for (let x = 0; x < p.width; x++) {
      const s = (y * p.width + x) * 4,
        t = ((y + margin) * W + x + margin) * 4,
        a = p.data[s + 3] / 255;
      for (let c = 0; c < 3; c++) data[t + c] = p.data[s + c] * a + bg * (1 - a);
    }
  return { width: W, height: H, data };
}

/** A plain picture with a bright shape drawn by `inside(x, y)` on black. */
function shape(w: number, h: number, inside: (x: number, y: number) => boolean): Pixels {
  const data = new Uint8ClampedArray(w * h * 4);
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      const v = inside(x, y) ? 200 : 4;
      data.set([v, v * 0.8, v * 0.4, 255], (y * w + x) * 4);
    }
  return { width: w, height: h, data };
}

const faceA = readPng("static/assistant/face-a.png");

describe("face cut-out", () => {
  it("cuts face a back out of a black background and frames it with the head at the top", () => {
    const pic = onBackground(faceA, 6, 60);
    expect(edgeLevel(pic)).toBeLessThan(20);
    const r = cutOut(pic);
    expect(r.problems).toEqual([]);
    expect(r.warnings).toEqual([]);
    // most of face a's own shape stays (its dark fur is not eaten from the edge)
    let own = 0,
      kept = 0;
    for (let y = 0; y < faceA.height; y++)
      for (let x = 0; x < faceA.width; x++)
        if (faceA.data[(y * faceA.width + x) * 4 + 3] > 128) {
          own++;
          if (r.alpha[(y + 60) * pic.width + x + 60] > 128) kept++;
        }
    expect(kept / own).toBeGreaterThan(0.85);
    // the frame is a square round the bust, centred across, starting near the top of the head
    const f = r.frame!;
    expect(f.size).toBeGreaterThan(faceA.width * 0.7);
    expect(f.size).toBeLessThan(pic.width);
    expect(Math.abs(f.x + f.size / 2 - pic.width / 2)).toBeLessThan(pic.width * 0.05);
    expect(f.y).toBeLessThan(60 + faceA.height * 0.1);
    // nothing of the background is left outside the bust
    expect(r.alpha[0]).toBe(0);
    expect(r.alpha[pic.width * pic.height - 1]).toBe(0);
  });

  it("refuses a grey background and says why", () => {
    const r = cutOut(onBackground(faceA, 128, 40));
    expect(r.frame).toBeNull();
    expect(r.problems[0]).toMatch(/background is not dark enough/);
  });

  it("says when nothing is left or the face is too small", () => {
    expect(cutOut(shape(200, 200, () => false)).problems[0]).toMatch(/Nothing is left/);
    expect(cutOut(shape(400, 400, (x, y) => Math.hypot(x - 200, y - 200) < 20)).problems[0]).toMatch(/too small/);
  });

  it("warns about a side view but still frames it", () => {
    // a head with its snout reaching out to one side only
    const side = shape(
      300,
      300,
      (x, y) => Math.hypot(x - 120, y - 110) < 70 || (y > 90 && y < 140 && x > 120 && x < 250),
    );
    const r = cutOut(side);
    expect(r.problems).toEqual([]);
    expect(r.warnings[0]).toMatch(/turned to the side/);
    expect(r.frame).not.toBeNull();
    // a round head straight on matches its mirror
    const front = shape(300, 300, (x, y) => Math.hypot(x - 150, y - 140) < 90);
    const box = { x0: 60, y0: 50, x1: 240, y1: 230 };
    expect(mirrorMatch(cutOut(front).alpha, 300, box)).toBeGreaterThan(0.95);
  });

  it("frames a wide area with the top kept near the top", () => {
    expect(frameFor({ x0: 100, y0: 50, x1: 299, y1: 149 })).toEqual({ x: 94, y: 44, size: 212 });
  });
});

describe("face profile", () => {
  it("gives face a's numbers back from taps on face a's eyes and mouth", () => {
    const p = profileFromTaps(DEFAULT_PROFILE.eyes[1], DEFAULT_PROFILE.eyes[0], [0, 0.148]);
    expect(p.eyes).toEqual(DEFAULT_PROFILE.eyes);
    expect(p.jaw).toEqual(DEFAULT_PROFILE.jaw);
    expect(p.mouthX).toBe(0);
    for (let i = 0; i < 2; i++) expect(p.muzzle[i]).toBeCloseTo(DEFAULT_PROFILE.muzzle[i], 2);
    for (let i = 0; i < 4; i++) expect(p.head[i]).toBeCloseTo(DEFAULT_PROFILE.head[i], 2);
    expect(p.neck).toBeCloseTo(DEFAULT_PROFILE.neck, 3);
  });

  it("scales the jaw and head with the distance between the eyes", () => {
    const p = profileFromTaps([-0.07, -0.1], [0.07, -0.1], [0, 0.07]);
    expect(p.jaw[2]).toBeCloseTo(0.05, 2);
    expect(p.head[2]).toBeCloseTo(0.15, 2);
  });

  it("falls back to face a for anything broken in a stored profile", () => {
    expect(parseProfile(null)).toEqual(DEFAULT_PROFILE);
    expect(parseProfile({ eyes: "x", jaw: [0.2, "y"] }).jaw).toEqual([0.2, 0.206, 0.1]);
  });
});
