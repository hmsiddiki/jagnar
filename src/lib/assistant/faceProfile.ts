/**
 * PLAN-ASSISTANT 8: where the parts of a face picture are, so any face (Jagnar's own or one the user brings) moves
 * right: the eyes glow, the jaw drops below the mouth, the snout comes forward when the head turns. All in face units:
 * the square picture runs from -0.5 to 0.5 across and down, 0 is its centre.
 */

/** The ready prompt the user gives Gemini with their photo (owner's wording, PLAN-ASSISTANT 8). */
export const FACE_PROMPT =
  "Turn the person or animal in my picture into a front-facing head-and-shoulders bust made entirely of glowing gold binary digits (0 and 1) on a dark polished surface, like a digital sculpture. Facing straight at the camera, eyes open, mouth closed, centred, head near the top. Plain pure black background, nothing else. Square image.";

export type Point = [number, number];

export interface FaceProfile {
  /** The two eye centres, left then right as seen. */
  eyes: [Point, Point];
  /** Below the mouth line the jaw drops: mouth line y, chin y, half width. */
  jaw: [number, number, number];
  /** Where the mouth is across (the jaw drops around it). */
  mouthX: number;
  /** The snout's centre: the part that comes forward most. */
  muzzle: Point;
  /** The head as an ellipse: centre x, centre y, half width, half height. */
  head: [number, number, number, number];
  /** Where the head ends and the shoulders begin (they stay still when the head turns). */
  neck: number;
}

/** Jagnar's own face (face a). */
export const DEFAULT_PROFILE: FaceProfile = {
  eyes: [
    [-0.133, -0.186],
    [0.146, -0.184],
  ],
  jaw: [0.148, 0.206, 0.1],
  mouthX: 0,
  muzzle: [0, 0.06],
  head: [0, -0.08, 0.3, 0.32],
  neck: 0.2,
};

/** Face a's distance between the eyes: the other parts are measured against it. */
const EYE_GAP = Math.hypot(0.146 + 0.133, -0.184 + 0.186);

const clamp = (n: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, n));

/**
 * A profile from the user's three taps (two eyes and the mouth, in face units). The rest (chin, jaw width, snout, the
 * head's size, the neck) follows from them with face a's proportions.
 */
export function profileFromTaps(a: Point, b: Point, mouth: Point): FaceProfile {
  const [l, r] = a[0] <= b[0] ? [a, b] : [b, a];
  const k = clamp(Math.hypot(r[0] - l[0], r[1] - l[1]) / EYE_GAP, 0.3, 2.5);
  const eyeX = (l[0] + r[0]) / 2,
    eyeY = (l[1] + r[1]) / 2;
  const mouthY = Math.max(mouth[1], eyeY + 0.05);
  const r3 = (n: number) => Math.round(n * 1000) / 1000;
  return {
    eyes: [
      [r3(l[0]), r3(l[1])],
      [r3(r[0]), r3(r[1])],
    ],
    jaw: [r3(mouthY), r3(mouthY + 0.058 * k), r3(0.1 * k)],
    mouthX: r3(mouth[0]),
    muzzle: [r3(mouth[0]), r3(eyeY + (mouthY - eyeY) * 0.735)],
    head: [r3((eyeX + mouth[0]) / 2), r3(eyeY + 0.105 * k), r3(0.3 * k), r3(0.32 * k)],
    neck: r3(mouthY + 0.052 * k),
  };
}

/** A stored profile read back; anything missing or broken falls back to face a's numbers. */
export function parseProfile(raw: unknown): FaceProfile {
  const d = DEFAULT_PROFILE;
  if (!raw || typeof raw !== "object") return d;
  const o = raw as Record<string, unknown>;
  const num = (v: unknown, f: number) => (typeof v === "number" && Number.isFinite(v) ? clamp(v, -1, 1) : f);
  const pt = (v: unknown, f: Point): Point => (Array.isArray(v) ? [num(v[0], f[0]), num(v[1], f[1])] : f);
  const eyes = Array.isArray(o.eyes) ? o.eyes : [];
  const jaw = Array.isArray(o.jaw) ? o.jaw : [];
  const head = Array.isArray(o.head) ? o.head : [];
  return {
    eyes: [pt(eyes[0], d.eyes[0]), pt(eyes[1], d.eyes[1])],
    jaw: [num(jaw[0], d.jaw[0]), num(jaw[1], d.jaw[1]), num(jaw[2], d.jaw[2])],
    mouthX: num(o.mouthX, d.mouthX),
    muzzle: pt(o.muzzle, d.muzzle),
    head: [num(head[0], d.head[0]), num(head[1], d.head[1]), num(head[2], d.head[2]), num(head[3], d.head[3])],
    neck: num(o.neck, d.neck),
  };
}
