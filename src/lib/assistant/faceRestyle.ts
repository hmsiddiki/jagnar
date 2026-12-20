/**
 * PLAN-ASSISTANT 9: a face from any photo, offline, for people who do not use Gemini. The user marks the person or
 * animal (an oval they move and size, plus a brush to add or take away); everything outside goes pure black, the
 * subject is darkened and warmed to gold, and a grid of 0 and 1 digits is laid over it, each digit as bright as the
 * photo is there and tinted by the photo's colour. The result goes through the same cut-out, framing, eye and mouth
 * taps as a Gemini picture (faceCutout.ts). Pure pixel work: the same in the app and in the tests.
 */

import type { Pixels } from "./faceCutout";

export interface Oval {
  /** Centre and half sizes, in the photo's pixels. */
  cx: number;
  cy: number;
  rx: number;
  ry: number;
}

/** A first guess for the oval: a head-and-shoulders area in the middle of the photo. */
export function defaultOval(w: number, h: number): Oval {
  return { cx: w / 2, cy: h * 0.47, rx: w * 0.3, ry: h * 0.4 };
}

/** 255 inside the oval, 0 outside. */
export function ovalMask(w: number, h: number, o: Oval): Uint8ClampedArray {
  const m = new Uint8ClampedArray(w * h);
  if (o.rx <= 0 || o.ry <= 0) return m;
  for (let y = 0; y < h; y++) {
    const dy = (y + 0.5 - o.cy) / o.ry;
    if (Math.abs(dy) > 1) continue;
    const half = o.rx * Math.sqrt(1 - dy * dy);
    const x0 = Math.max(0, Math.ceil(o.cx - half - 0.5)),
      x1 = Math.min(w - 1, Math.floor(o.cx + half - 0.5));
    m.fill(255, y * w + x0, y * w + x1 + 1);
  }
  return m;
}

/** Softens the mask's edge: a box blur of radius `r` across and then down. */
export function softenMask(m: Uint8ClampedArray, w: number, h: number, r: number): Uint8ClampedArray {
  if (r < 1) return m;
  const pass = (src: Uint8ClampedArray, len: number, lines: number, at: (l: number, i: number) => number) => {
    const out = new Uint8ClampedArray(src.length);
    for (let L = 0; L < lines; L++) {
      let s = 0;
      for (let i = -r; i <= r; i++) s += src[at(L, Math.min(len - 1, Math.max(0, i)))];
      for (let i = 0; i < len; i++) {
        out[at(L, i)] = s / (2 * r + 1);
        s += src[at(L, Math.min(len - 1, i + r + 1))] - src[at(L, Math.max(0, i - r))];
      }
    }
    return out;
  };
  return pass(
    pass(m, w, h, (y, x) => y * w + x),
    h,
    w,
    (x, y) => y * w + x,
  );
}

/** The digits as 5 x 7 pixel glyphs, row by row (1 = lit). */
const GLYPHS: Record<0 | 1, string[]> = {
  0: ["01110", "10001", "10011", "10101", "11001", "10001", "01110"],
  1: ["00100", "01100", "00100", "00100", "00100", "00100", "01110"],
};

/** A fixed 0 or 1 for a cell, so the same photo always gives the same face. */
const bitFor = (c: number, r: number): 0 | 1 => ((((c * 73856093) ^ (r * 19349663)) >>> 0) % 7 < 3 ? 1 : 0);

const lumOf = (r: number, g: number, b: number) => 0.3 * r + 0.59 * g + 0.11 * b;

/** Gold, as face a's digits glow; the dark base under them is the same tone, dimmer. */
const GOLD: [number, number, number] = [255, 196, 96];
/** How much of the photo's own colour shows through the gold (its light is always kept). */
const PHOTO_TINT = 0.28;
/** The base never goes darker than this (0..1) inside the subject, so the cut-out does not take it for background. */
const BASE_FLOOR = 0.2;

export interface RestyleOptions {
  /** The digit grid's cell size in pixels (default: the shorter side / 56, at least 8). */
  cell?: number;
}

/**
 * The restyle: `mask` (0..255 a pixel, soft edge welcome) says what is the subject. Outside it the result is pure
 * black; inside, a darkened gold copy of the photo with a digit in every cell, as bright as the photo is there.
 */
export function restyle(photo: Pixels, mask: Uint8ClampedArray, opts: RestyleOptions = {}): Pixels {
  const { width: w, height: h, data: d } = photo;
  const n = w * h;
  // the photo's light inside the subject, stretched between its darker and brighter parts (any exposure works)
  const hist = new Uint32Array(256);
  let count = 0;
  for (let i = 0; i < n; i++)
    if (mask[i] > 128) {
      hist[Math.round(lumOf(d[i * 4], d[i * 4 + 1], d[i * 4 + 2]))]++;
      count++;
    }
  const pct = (q: number) => {
    let s = 0;
    for (let v = 0; v < 256; v++) if ((s += hist[v]) >= q * count) return v;
    return 255;
  };
  const lo = count ? pct(0.03) : 0,
    hi = count ? Math.max(lo + 1, pct(0.97)) : 255;
  const light = (i: number) => Math.min(1, Math.max(0, (lumOf(d[i * 4], d[i * 4 + 1], d[i * 4 + 2]) - lo) / (hi - lo)));

  const out = new Uint8ClampedArray(n * 4);
  for (let i = 0; i < n; i++) out[i * 4 + 3] = 255;

  // the gold tone for a pixel: the gold mixed with the photo's own colour (as a hue, at the photo's brightness 1)
  const tone = (i: number, k: number): [number, number, number] => {
    const r = d[i * 4],
      g = d[i * 4 + 1],
      b = d[i * 4 + 2];
    const mx = Math.max(r, g, b, 1);
    return [
      k * ((1 - PHOTO_TINT) * GOLD[0] + (PHOTO_TINT * 255 * r) / mx),
      k * ((1 - PHOTO_TINT) * GOLD[1] + (PHOTO_TINT * 255 * g) / mx),
      k * ((1 - PHOTO_TINT) * GOLD[2] + (PHOTO_TINT * 255 * b) / mx),
    ];
  };

  // the base: darkened and warmed
  for (let i = 0; i < n; i++) {
    const a = mask[i] / 255;
    if (a <= 0) continue;
    const [r, g, b] = tone(i, (BASE_FLOOR + 0.16 * light(i)) * a);
    out[i * 4] = r;
    out[i * 4 + 1] = g;
    out[i * 4 + 2] = b;
  }

  // the digits: one per cell, its brightness the cell's light (bright parts of the photo glow, dark parts stay dim)
  const cell = Math.max(8, Math.round(opts.cell ?? Math.min(w, h) / 56));
  const gw = Math.max(1, Math.floor(cell * 0.62)),
    gh = Math.max(1, Math.floor(cell * 0.86));
  for (let cy = 0, row = 0; cy + cell <= h; cy += cell, row++)
    for (let cx = 0, col = 0; cx + cell <= w; cx += cell, col++) {
      let s = 0,
        sa = 0,
        cnt = 0;
      for (let y = cy; y < cy + cell; y++)
        for (let x = cx; x < cx + cell; x++) {
          const i = y * w + x;
          s += light(i) * mask[i];
          sa += mask[i];
          cnt++;
        }
      if (sa / cnt < 64) continue; // mostly background: no digit
      const L = s / sa;
      const glyph = GLYPHS[bitFor(col, row)];
      const ox = cx + Math.floor((cell - gw) / 2),
        oy = cy + Math.floor((cell - gh) / 2);
      const k = 0.3 + 0.95 * L ** 1.2;
      for (let y = 0; y < gh; y++) {
        const gr = glyph[Math.min(6, Math.floor((y * 7) / gh))];
        for (let x = 0; x < gw; x++) {
          if (gr[Math.min(4, Math.floor((x * 5) / gw))] !== "1") continue;
          const i = (oy + y) * w + ox + x;
          const a = mask[i] / 255;
          if (a <= 0) continue;
          const [r, g, b] = tone(i, k * a);
          // the digit glows over the base (screen blend: never darker than the base)
          out[i * 4] = 255 - ((255 - out[i * 4]) * (255 - r)) / 255;
          out[i * 4 + 1] = 255 - ((255 - out[i * 4 + 1]) * (255 - g)) / 255;
          out[i * 4 + 2] = 255 - ((255 - out[i * 4 + 2]) * (255 - b)) / 255;
        }
      }
    }
  return { width: w, height: h, data: out };
}
