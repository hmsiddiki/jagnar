/**
 * PLAN-ASSISTANT 6d (owner 2026-12-20): the head moves a little with the conversation, as a real head would. Talking:
 * small nods on the stressed parts of its own voice, a slow drift, a dip at the end of a sentence. Listening: the head
 * tilts and leans in, with a small "mm-hm" nod when the user pauses after speaking. Thinking: a glance up and aside.
 * Idle stays completely still. Angles are in radians, a few degrees at most; `amount` scales all of it (0 = never moves).
 *
 * `headPoint` turns a point of the face picture into where it shows with the head turned, using a simple depth for the
 * head (the snout comes forward, the ears and the outline sit back, the shoulders stay where they are).
 */

import type { FaceState } from "./faceEngine";
import { DEFAULT_PROFILE, type FaceProfile } from "./faceProfile";

export interface PoseInput {
  state: FaceState;
  /** Its own voice while talking, 0..1. */
  voice: number;
  /** The user's voice while it listens, 0..1. */
  heard: number;
  /** It is thinking about an answer (between hearing and speaking). */
  thinking: boolean;
}

const NOD_K = 60; // the nod's spring and damping: one soft dip and back
const NOD_C = 9;

export class HeadPose {
  /** The smoothed angles, without the nod. */
  private yawS = 0;
  private pitchS = 0;
  private rollS = 0;
  /** A nod: a short dip on a spring, added to the pitch. */
  private nod = 0;
  private nodV = 0;
  /** The voice's slow average: a stress is the voice rising well above it. */
  private slow = 0;
  private lastPeak = -9;
  private talkFor = 0;
  private quietFor = 0;
  private heardFor = 0;
  private heardQuiet = 0;
  private lastAck = -9;
  /** 1 = full movement; less in small places, 0 with reduced motion. */
  amount = 1;

  get yaw(): number {
    return this.yawS * this.amount;
  }
  get pitch(): number {
    return (this.pitchS + this.nod) * this.amount;
  }
  get roll(): number {
    return this.rollS * this.amount;
  }
  /** Whether the head is away from its rest at all (else the face is drawn the plain way). */
  get moving(): boolean {
    return Math.abs(this.yaw) + Math.abs(this.pitch) + Math.abs(this.roll) > 0.0015;
  }

  /** A nod now: `v` is how strong (a dip of about v / 8 radians). */
  private kick(v: number): void {
    this.nodV += v;
  }

  step(t: number, dt: number, s: PoseInput): void {
    let yaw = 0,
      pitch = 0,
      roll = 0;
    if (s.state === "talk") {
      this.slow += (s.voice - this.slow) * Math.min(1, dt * 3);
      // a stress: the voice jumps above its average (not more often than about three times a second)
      if (s.voice - this.slow > 0.22 && t - this.lastPeak > 0.32) {
        this.kick(0.6 * (0.3 + s.voice));
        this.lastPeak = t;
      }
      if (s.voice > 0.08) {
        this.talkFor += dt;
        this.quietFor = 0;
      } else {
        this.quietFor += dt;
        // the end of a sentence: a short quiet after a while of speech
        if (this.quietFor > 0.25 && this.talkFor > 0.8) {
          this.kick(0.35);
          this.talkFor = 0;
        }
      }
      yaw = 0.035 * Math.sin(t * 0.63) + 0.015 * Math.sin(t * 1.7);
      roll = 0.012 * Math.sin(t * 0.41);
    } else {
      this.slow = 0;
      this.talkFor = 0;
      this.quietFor = 0;
    }
    if (s.state === "listen") {
      // leaning in with a tilt; a small nod when the user stops after a while of speaking
      yaw = 0.03;
      pitch = 0.025;
      roll = 0.065;
      if (s.heard > 0.12) {
        this.heardFor += dt;
        this.heardQuiet = 0;
      } else {
        this.heardQuiet += dt;
        if (this.heardQuiet > 0.5 && this.heardFor > 1 && t - this.lastAck > 2.5) {
          this.kick(0.4);
          this.lastAck = t;
          this.heardFor = 0;
        }
      }
    } else {
      this.heardFor = 0;
      this.heardQuiet = 0;
    }
    if (s.state === "idle" && s.thinking) {
      yaw = -0.06;
      pitch = -0.05;
      roll = -0.02;
    }
    const k = Math.min(1, dt * 2.2);
    this.yawS += (yaw - this.yawS) * k;
    this.pitchS += (pitch - this.pitchS) * k;
    this.rollS += (roll - this.rollS) * k;
    // the nod's spring, in small sub-steps so a slow frame cannot make it swing
    const n = Math.max(1, Math.ceil(dt / 0.008));
    for (let i = 0; i < n; i++) {
      const h = dt / n;
      this.nodV += (-NOD_K * this.nod - NOD_C * this.nodV) * h;
      this.nod += this.nodV * h;
    }
    if (Math.abs(this.nod) < 1e-5 && Math.abs(this.nodV) < 1e-4) this.nod = this.nodV = 0;
  }
}

const ease = (x: number): number => (x < 0 ? 0 : x > 1 ? 1 : x * x * (3 - 2 * x));

/** How far a point of the face (face units, -0.5..0.5) stands out towards the viewer. */
export function headDepth(u: number, v: number, f: FaceProfile = DEFAULT_PROFILE): number {
  const [hx, hy, rx, ry] = f.head,
    [mx, my] = f.muzzle,
    mr = 0.11 * (rx / 0.3);
  const ex = (u - hx) / rx,
    ey = (v - hy) / ry;
  const e = 1 - ex * ex - ey * ey;
  const head = e > 0 ? Math.sqrt(e) * 0.22 : 0;
  const muzzle = 0.12 * Math.exp(-(((u - mx) / mr) ** 2 + ((v - my) / mr) ** 2));
  return head + muzzle;
}

/** How much a point belongs to the head (1) or to the shoulders below the chin (0, they stay still). */
export function headWeight(v: number, neck = DEFAULT_PROFILE.neck): number {
  return 1 - ease((v - neck) / 0.15);
}

/** The neck the head turns about: a little below where the head ends, behind the face (face units). */
const pivotOf = (f: FaceProfile): [number, number, number] => [f.head[0], f.neck + 0.02, -0.1];

/** Where the face point (u, v) shows with the head at yaw / pitch / roll (all radians), in face units. */
export function headPoint(
  u: number,
  v: number,
  yaw: number,
  pitch: number,
  roll: number,
  f: FaceProfile = DEFAULT_PROFILE,
): [number, number] {
  const w = headWeight(v, f.neck);
  if (w <= 0) return [u, v];
  const a = yaw * w,
    b = pitch * w,
    c = roll * w;
  const PIVOT = pivotOf(f);
  const x = u - PIVOT[0],
    y = v - PIVOT[1],
    z = headDepth(u, v, f) - PIVOT[2];
  // turn (about the up axis), nod (nose down for a positive pitch), tilt (in the picture's plane)
  const x1 = x * Math.cos(a) + z * Math.sin(a),
    z1 = -x * Math.sin(a) + z * Math.cos(a);
  const y1 = y * Math.cos(b) + z1 * Math.sin(b),
    z2 = -y * Math.sin(b) + z1 * Math.cos(b);
  const x2 = x1 * Math.cos(c) - y1 * Math.sin(c),
    y2 = x1 * Math.sin(c) + y1 * Math.cos(c);
  // a mild perspective: what comes nearer grows a little (no change at rest)
  const p = (1 + 0.3 * z2) / (1 + 0.3 * z);
  return [x2 * p + PIVOT[0], y2 * p + PIVOT[1]];
}
