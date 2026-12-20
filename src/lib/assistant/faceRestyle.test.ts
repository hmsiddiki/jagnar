import { describe, expect, it } from "vitest";
import { cutOut, type Pixels } from "./faceCutout";
import { defaultOval, ovalMask, restyle, softenMask } from "./faceRestyle";

const lum = (d: Uint8ClampedArray, k: number) => 0.3 * d[k] + 0.59 * d[k + 1] + 0.11 * d[k + 2];

/** A test photo: a grey (or coloured) background and an oval "head" lit from the left. */
function photo(w: number, h: number, bg: [number, number, number] = [128, 128, 128]): Pixels {
  const data = new Uint8ClampedArray(w * h * 4);
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      const k = (y * w + x) * 4;
      const dx = (x - w / 2) / (w * 0.28),
        dy = (y - h * 0.47) / (h * 0.38);
      if (dx * dx + dy * dy <= 1) {
        const v = 230 - 170 * (x / w); // bright on the left, darker on the right
        data.set([v, v * 0.85, v * 0.7, 255], k);
      } else data.set([...bg, 255], k);
    }
  return { width: w, height: h, data };
}

describe("restyle", () => {
  const W = 256,
    H = 256;
  const p = photo(W, H);
  const mask = softenMask(ovalMask(W, H, defaultOval(W, H)), W, H, 2);
  const out = restyle(p, mask);

  it("turns everything outside the marked area pure black", () => {
    let outside = 0;
    for (let i = 0; i < W * H; i++)
      if (mask[i] === 0) {
        outside++;
        expect([out.data[i * 4], out.data[i * 4 + 1], out.data[i * 4 + 2], out.data[i * 4 + 3]]).toEqual([
          0, 0, 0, 255,
        ]);
      }
    expect(outside).toBeGreaterThan(W * H * 0.2);
  });

  it("lays digits over the subject: bright glyph pixels on a dimmer base", () => {
    // across the rows through the middle the brightness jumps up and down (digits and the gaps between them)
    let jumps = 0;
    for (let y = Math.round(H * 0.4); y < H * 0.55; y++)
      for (let x = Math.round(W * 0.3); x < W * 0.7; x++) {
        const a = lum(out.data, (y * W + x) * 4),
          b = lum(out.data, (y * W + x + 1) * 4);
        if (Math.abs(a - b) > 25) jumps++;
      }
    expect(jumps).toBeGreaterThan(100);
  });

  it("keeps the photo's light: the lit side comes out brighter", () => {
    let left = 0,
      right = 0;
    for (let y = Math.round(H * 0.3); y < H * 0.6; y++)
      for (let x = 0; x < W / 2; x++) {
        left += lum(out.data, (y * W + x) * 4);
        right += lum(out.data, (y * W + W - 1 - x) * 4);
      }
    expect(left).toBeGreaterThan(right * 1.15);
  });

  it("is warm gold, not grey", () => {
    let r = 0,
      b = 0;
    for (let i = 0; i < W * H; i++)
      if (mask[i] === 255) {
        r += out.data[i * 4];
        b += out.data[i * 4 + 2];
      }
    expect(r).toBeGreaterThan(b * 1.6);
  });

  it("passes the cut-out's checks and frames the head", () => {
    const r = cutOut(out);
    expect(r.problems).toEqual([]);
    expect(r.warnings).toEqual([]);
    expect(r.frame).not.toBeNull();
    // the cut keeps the marked area whole (the dark base is not taken for background)
    let kept = 0,
      marked = 0;
    for (let i = 0; i < W * H; i++)
      if (mask[i] === 255) {
        marked++;
        if (r.alpha[i] > 128) kept++;
      }
    expect(kept / marked).toBeGreaterThan(0.97);
  });

  it("works on a coloured background and a photo with a dark subject", () => {
    const q = photo(W, H, [40, 160, 70]);
    for (let i = 0; i < W * H; i++)
      if (q.data[i * 4 + 1] !== 160) for (let c = 0; c < 3; c++) q.data[i * 4 + c] = q.data[i * 4 + c] * 0.25;
    const r = cutOut(restyle(q, mask));
    expect(r.problems).toEqual([]);
  });

  it("makes a 1024 face quickly", () => {
    const big = photo(1024, 1024);
    const m = softenMask(ovalMask(1024, 1024, defaultOval(1024, 1024)), 1024, 1024, 4);
    const t = performance.now();
    restyle(big, m);
    expect(performance.now() - t).toBeLessThan(1500);
  });
});

describe("marking", () => {
  it("fills the oval and softens its edge", () => {
    const m = ovalMask(100, 100, { cx: 50, cy: 50, rx: 30, ry: 40 });
    expect(m[50 * 100 + 50]).toBe(255);
    expect(m[50 * 100 + 5]).toBe(0);
    expect(m[5 * 100 + 50]).toBe(0);
    const s = softenMask(m, 100, 100, 3);
    expect(s[50 * 100 + 50]).toBe(255);
    const edge = s[50 * 100 + 20];
    expect(edge).toBeGreaterThan(0);
    expect(edge).toBeLessThan(255);
  });
});
