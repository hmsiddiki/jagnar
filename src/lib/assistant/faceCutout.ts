/**
 * PLAN-ASSISTANT 8: turning a picture the user brings (made by Gemini from the ready prompt: a gold digit bust on plain
 * black) into a face Jagnar can animate, with no model. The black background is cut away from the edges inward, the
 * edge is softened, and what is left is framed in a square with the head near the top. The checks say in plain words
 * why a picture does not fit. All of it works on raw pixels, so it is the same in the app and in the tests.
 */

export interface Pixels {
  width: number;
  height: number;
  /** RGBA, 4 bytes a pixel, row by row. */
  data: Uint8ClampedArray;
}

export interface Frame {
  /** The square to cut, in the picture's pixels (it may reach past the edges: that part stays transparent). */
  x: number;
  y: number;
  size: number;
}

export interface CutResult {
  /** How opaque each pixel stays, 0..255 (0 = background). */
  alpha: Uint8ClampedArray;
  /** The background's brightness found along the edges, 0..255. */
  background: number;
  /** Where to frame it, or null when nothing is left. */
  frame: Frame | null;
  /** Reasons the picture cannot be used (empty = it fits). */
  problems: string[];
  /** Things that may look odd but do not stop it. */
  warnings: string[];
}

const lum = (d: Uint8ClampedArray, k: number) => 0.3 * d[k] + 0.59 * d[k + 1] + 0.11 * d[k + 2];

/** The background is dark enough when the edges' typical brightness is at most this. */
export const DARK_ENOUGH = 60;
/** How much brighter than the background a pixel may be and still count as background. */
const TOLERANCE = 28;

/** The typical brightness along the picture's four edges (the median). */
export function edgeLevel(p: Pixels): number {
  const { width: w, height: h, data: d } = p;
  const v: number[] = [];
  for (let x = 0; x < w; x++) v.push(lum(d, x * 4), lum(d, ((h - 1) * w + x) * 4));
  for (let y = 1; y < h - 1; y++) v.push(lum(d, y * w * 4), lum(d, (y * w + w - 1) * 4));
  v.sort((a, b) => a - b);
  return v[Math.floor(v.length / 2)] ?? 0;
}

/**
 * Floods from the edges over the dark background and keeps everything it cannot reach; already transparent pixels
 * count as background too. The kept area's edge is softened over about a pixel.
 */
export function cutAlpha(p: Pixels, background: number): Uint8ClampedArray {
  const { width: w, height: h, data: d } = p;
  const limit = background + TOLERANCE;
  const isBg = (i: number) => d[i * 4 + 3] < 40 || lum(d, i * 4) <= limit;
  const seen = new Uint8Array(w * h);
  const stack: number[] = [];
  const push = (i: number) => {
    if (!seen[i] && isBg(i)) {
      seen[i] = 1;
      stack.push(i);
    }
  };
  for (let x = 0; x < w; x++) {
    push(x);
    push((h - 1) * w + x);
  }
  for (let y = 0; y < h; y++) {
    push(y * w);
    push(y * w + w - 1);
  }
  while (stack.length) {
    const i = stack.pop()!,
      x = i % w;
    if (x > 0) push(i - 1);
    if (x < w - 1) push(i + 1);
    if (i >= w) push(i - w);
    if (i < (h - 1) * w) push(i + w);
  }
  // the gaps between the digits reach the edge in places: close them (grow the kept area, then shrink it back)
  const keep = new Uint8Array(w * h);
  for (let i = 0; i < w * h; i++) keep[i] = seen[i] ? 0 : 1;
  const r = Math.max(2, Math.round(Math.min(w, h) * 0.006));
  const closed = grow(grow(keep, w, h, r, 1), w, h, r, 0);
  // keep = 255, background = 0, then a 3 x 3 average for a soft edge (and the picture's own transparency on top)
  const out = new Uint8ClampedArray(w * h);
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++) {
      let s = 0,
        n = 0;
      for (let dy = -1; dy <= 1; dy++)
        for (let dx = -1; dx <= 1; dx++) {
          const X = x + dx,
            Y = y + dy;
          if (X < 0 || Y < 0 || X >= w || Y >= h) continue;
          s += closed[Y * w + X] ? 255 : 0;
          n++;
        }
      const i = y * w + x;
      out[i] = Math.min(s / n, d[i * 4 + 3]);
    }
  return out;
}

/**
 * Grows the cells equal to `v` by `r` pixels in every direction (a square), in two passes with running counts. Growing
 * the kept cells (v = 1) then the background (v = 0) closes small gaps and leaves the outline where it was.
 */
function grow(m: Uint8Array, w: number, h: number, r: number, v: 0 | 1): Uint8Array {
  const pass = (src: Uint8Array, len: number, lines: number, at: (line: number, i: number) => number) => {
    const out = new Uint8Array(src.length).fill(1 - v);
    for (let L = 0; L < lines; L++) {
      let count = 0;
      for (let i = 0; i < Math.min(r, len); i++) if (src[at(L, i)] === v) count++;
      for (let i = 0; i < len; i++) {
        if (i + r < len && src[at(L, i + r)] === v) count++;
        if (i - r - 1 >= 0 && src[at(L, i - r - 1)] === v) count--;
        if (count > 0) out[at(L, i)] = v;
      }
    }
    return out;
  };
  const rows = pass(m, w, h, (y, x) => y * w + x);
  return pass(rows, h, w, (x, y) => y * w + x);
}

/** The kept area's box (alpha over half), or null when nothing is kept. */
export function keptBox(alpha: Uint8ClampedArray, w: number, h: number) {
  let x0 = w,
    y0 = h,
    x1 = -1,
    y1 = -1,
    count = 0;
  for (let y = 0; y < h; y++)
    for (let x = 0; x < w; x++)
      if (alpha[y * w + x] > 128) {
        count++;
        if (x < x0) x0 = x;
        if (x > x1) x1 = x;
        if (y < y0) y0 = y;
        if (y > y1) y1 = y;
      }
  return x1 < 0 ? null : { x0, y0, x1, y1, count };
}

/** A square round the kept area: centred across, the head near the top, a small margin. */
export function frameFor(box: { x0: number; y0: number; x1: number; y1: number }): Frame {
  const bw = box.x1 - box.x0 + 1,
    bh = box.y1 - box.y0 + 1;
  const size = Math.round(Math.max(bw, bh) * 1.06);
  return {
    x: Math.round((box.x0 + box.x1 + 1) / 2 - size / 2),
    y: Math.round(box.y0 - size * 0.03),
    size,
  };
}

/**
 * How much the head's outline (the top half of the kept area) matches its own mirror image, 0..1. Each row's outline
 * runs from its 5th to its 95th percentile of kept pixels, so the gaps between the digits and loose specks do not count.
 * A face looking straight at the camera is close to 1; a side view (the snout reaching out to one side) is lower.
 */
export function mirrorMatch(
  alpha: Uint8ClampedArray,
  w: number,
  box: { x0: number; y0: number; x1: number; y1: number },
): number {
  const y1 = box.y0 + Math.floor((box.y1 - box.y0) / 2);
  const rows: [number, number][] = [];
  for (let y = box.y0; y <= y1; y++) {
    const xs: number[] = [];
    for (let x = box.x0; x <= box.x1; x++) if (alpha[y * w + x] > 128) xs.push(x);
    if (xs.length < 3) continue;
    rows.push([xs[Math.floor(xs.length * 0.05)], xs[Math.floor(xs.length * 0.95)]]);
  }
  let sw = 0,
    sm = 0;
  for (const [lo, hi] of rows) {
    sw += hi - lo;
    sm += ((lo + hi) / 2) * (hi - lo);
  }
  if (!sw) return 0;
  const mid = sm / sw;
  let both = 0,
    either = 0;
  for (const [lo, hi] of rows) {
    const mlo = 2 * mid - hi,
      mhi = 2 * mid - lo;
    const o = Math.max(0, Math.min(hi, mhi) - Math.max(lo, mlo));
    both += o;
    either += 2 * (hi - lo) - o;
  }
  return either ? both / either : 0;
}

/** Below this the head is taken for a side view. */
export const MIRROR_MIN = 0.72;

/** Cuts the background away and checks the picture; see `CutResult`. */
export function cutOut(p: Pixels): CutResult {
  const background = edgeLevel(p);
  const problems: string[] = [],
    warnings: string[] = [];
  if (background > DARK_ENOUGH) {
    problems.push(
      "The background is not dark enough to cut away. Ask Gemini again for a plain pure black background, nothing else.",
    );
    return { alpha: new Uint8ClampedArray(p.width * p.height).fill(255), background, frame: null, problems, warnings };
  }
  const alpha = cutAlpha(p, background);
  const box = keptBox(alpha, p.width, p.height);
  if (!box) {
    problems.push("Nothing is left after cutting the background away: the picture looks empty or all dark.");
    return { alpha, background, frame: null, problems, warnings };
  }
  const short = Math.min(p.width, p.height);
  if (Math.max(box.x1 - box.x0, box.y1 - box.y0) + 1 < short * 0.25 || box.count < 400) {
    problems.push(
      "The face is too small in the picture. Ask Gemini again for a head-and-shoulders bust that fills it.",
    );
    return { alpha, background, frame: null, problems, warnings };
  }
  if (mirrorMatch(alpha, p.width, box) < MIRROR_MIN)
    warnings.push(
      "The head looks turned to the side. It works best facing straight at the camera: you can ask Gemini again.",
    );
  return { alpha, background, frame: frameFor(box), problems, warnings };
}
