/**
 * The assistant's face (face a, PLAN-ASSISTANT 4), from docs/mockups/jagnar-live-2.html as agreed by the owner on
 * 2026-12-20. The jaguar picture itself is shown, with matrix rain running down it column by column and two glowing eye
 * cores. Idle: completely still, eyes steady and dim; the rain fades out and stops, and once settled nothing needs
 * drawing (owner 2026-12-21: no CPU while it rests). Talking: it breathes (or a simple zoom), the jaw drops with the
 * voice and each eye glows unevenly with it. Listening: it comes a little closer (zoom in only, held) and the eyes
 * flicker. A big task breaks the picture into its own digits, which make one living orb (it swells, folds, throws out
 * bursts and turns); when the task is done the orb squeezes to a point, bangs open and the digits fly back into the face.
 *
 * The engine knows nothing of Svelte: `want` sets the state, `step` moves everything on by one frame and `draw` paints
 * one frame on a 2D canvas. The canvas stays transparent outside the face, so the face can float over anything.
 */

import { HeadPose, headPoint } from "./headPose";
import { DEFAULT_PROFILE, type FaceProfile } from "./faceProfile";

export type FaceState = "idle" | "talk" | "listen" | "task" | "finish";
export type FaceForm = "face" | "core" | "orb" | "point" | "bang";
export type FaceMotion = "breath" | "zoom";

/** How long the finish (squeeze, bang, digits back) takes before the face goes on with the wanted state. */
export const FINISH_SECONDS = 2.4;
/** The digits' scale at depth 0, so the picture and the digits line up. */
const D0 = 1 / 1.2;

export const ease = (x: number): number => (x < 0 ? 0 : x > 1 ? 1 : x * x * (3 - 2 * x));

/**
 * The face's state for the assistant's voice mode (off, muted, idle, listening, waiting, speaking, working, ...) and
 * whether a plan run is going on: a voice job ("looking into it") or a run makes the orb; thinking stays the still face.
 */
export function faceStateFor(mode: string, planRunning: boolean): FaceState {
  if (mode === "speaking") return "talk";
  if (mode === "listening") return "listen";
  if (mode === "working" || planRunning) return "task";
  return "idle";
}

/** Breathing: in for 40% of a 4.2 s breath, out for 60%. */
export function breath(t: number): number {
  const u = (t % 4.2) / 4.2;
  return u < 0.4 ? ease(u / 0.4) : 1 - ease((u - 0.4) / 0.6);
}

interface Digit {
  fx: number;
  fy: number;
  shade: number;
  c: number;
  x: number;
  y: number;
  z: number;
  vx: number;
  vy: number;
  vz: number;
  rgb: [number, number, number];
  bit: 0 | 1;
  k: number;
  dir: [number, number, number];
}

interface Column {
  x: number;
  head: number;
  speed: number;
  tail: number;
}

interface Burst {
  d: [number, number, number];
  w: number;
  amp: number;
  t: number;
  len: number;
}

/** The picture's pixels at a small size (n x n RGBA): the light gives the brightness, the alpha the outline. */
export interface FaceShape {
  n: number;
  light: Uint8ClampedArray;
  alpha: Uint8ClampedArray;
}

export class FaceEngine {
  /** The state shown now (a finish runs on its own before the wanted state shows). */
  shown: FaceState = "idle";
  /** The state the app wants: the face goes to it as soon as it can. */
  wanted: FaceState = "idle";
  motion: FaceMotion = "breath";
  /**
   * Only the orb, never the picture (small places like the sidebar tile, where a jaguar is too small to read). The
   * states show in the orb: idle calm, talking swells with the voice, listening comes a little closer, a task throws
   * out bursts, and a finished task squeezes to a point and bangs back into the orb.
   */
  orbOnly = false;
  /** Whether the body breathes while talking (the sidebar's small face does not, owner 2026-12-21: no CPU for it). */
  breathes = true;
  /**
   * Plain (owner 2026-12-21): the sidebar's face while a bigger face shows elsewhere (in the window, its own window or
   * flying). Always the face, never the orb; no rain, no jaw, no coming closer, no head turns. Only the eyes live: dim
   * while idle, steady while it works, flickering while it listens and with the voice while it talks. Idle and working
   * it settles, so nothing is drawn then.
   */
  plain = false;
  /** How much the matrix rain shows (smoothed: 0 while idle, so the idle face is still, 1 otherwise). */
  rainS = 0;
  /** Where the eyes, the jaw and the snout are in the picture (PLAN-ASSISTANT 8: any face). */
  profile: FaceProfile = DEFAULT_PROFILE;
  /** The head's small turns and nods with the conversation (PLAN-ASSISTANT 6d). */
  pose = new HeadPose();
  /** It is thinking about an answer (the head glances up and aside). */
  thinking = false;
  /** How fine the grid the turned head is drawn through is (cells per side). */
  warpCells = 14;
  private layer: HTMLCanvasElement | null = null;
  /** The picture shrunk smoothly to the size it is drawn at (see `scaled`), with the picture and size it was made for. */
  private shrunk: { img: CanvasImageSource; px: number; canvas: HTMLCanvasElement } | null = null;
  /** How much brighter the eyes are drawn (small faces need a touch more to read). */
  eyeBoost = 1;
  /** How strong the matrix rain over the picture is: in a small tile it covers most of the face and washes its gold
   *  to white, so it is turned down there. */
  rainGain = 1;
  /** The orb's turn so far, and how lively it is now (smoothed: 0 calm while idle, 1 otherwise). */
  private spin = 0;
  liveS = 0;
  phaseAt = 0;
  now = 0;
  /** Smoothed so a change never jumps: how much the body moves, how close it is, each eye's light. */
  moveS = 0;
  nearS = 1;
  eyeS = [0.45, 0.45];
  /** The picture's opacity (it shows in the face form; the digits show in the orb). */
  picA = 1;
  /** The voice now, 0..1 (its own speech while talking). */
  voice = 0;
  digits: Digit[] = [];
  pairs: [number, number][] = [];
  columns: Column[] = [];
  bursts: Burst[] = [];
  private nextBurst = 0;
  private banged = false;
  private lastT = 0;
  private waves: number[][];
  private rand: () => number;
  /** Face units per pixel size of the digits: the font size over the face size. */
  private fsRatio = 1 / 74;

  constructor(rand: () => number = Math.random) {
    this.rand = rand;
    this.waves = [...Array(5)].map(() => {
      const a = rand() * 6.28,
        b = Math.acos(2 * rand() - 1);
      return [
        Math.sin(b) * Math.cos(a),
        Math.cos(b),
        Math.sin(b) * Math.sin(a),
        2 + rand() * 3,
        0.3 + rand() * 0.6,
        rand() * 6,
      ];
    });
  }

  /** The form drawn now: face, the core (task start), the orb, or the finish (point, bang, then face). */
  get form(): FaceForm {
    const since = this.now - this.phaseAt;
    if (this.plain) return "face";
    if (this.shown === "finish") return since < 0.7 ? "point" : since < 0.85 ? "bang" : this.orbOnly ? "orb" : "face";
    if (this.orbOnly) return "orb";
    if (this.shown === "task") return since < 0.5 ? "core" : "orb";
    return "face";
  }

  /** The app wants this state. Leaving a task always goes through the finish first. */
  want(s: FaceState): void {
    this.wanted = s === "finish" ? "idle" : s;
    if (this.shown === "finish") return; // the finish plays out first; step() then shows what is wanted
    if (this.plain) return this.show(this.wanted); // plain: no orb, so no finish
    if (this.shown === "task" && this.wanted !== "task") return this.show("finish");
    this.show(this.wanted);
  }

  private show(s: FaceState): void {
    if (s === this.shown) return;
    this.shown = s;
    this.phaseAt = this.now;
    if (s === "task") this.nextBurst = 0;
  }

  /**
   * Builds the digits from the picture. `fsRatio` is the digit size over the face size: small faces use bigger digits
   * relative to themselves, so the orb never has too many to read. Digits already in an orb keep their places.
   */
  build(shape: FaceShape, fsRatio = 1 / 74): void {
    this.fsRatio = fsRatio;
    const { n, light: d, alpha: m } = shape;
    let top = 1;
    for (let k = 0; k < d.length; k += 4)
      if (m[k + 3] > 128) top = Math.max(top, 0.3 * d[k] + 0.6 * d[k + 1] + 0.1 * d[k + 2]);
    const idx = (x: number, y: number) =>
      (Math.min(n - 1, Math.max(0, Math.round((y + 0.5) * n))) * n +
        Math.min(n - 1, Math.max(0, Math.round((x + 0.5) * n)))) *
      4;
    const shadeAt = (x: number, y: number): number | null => {
      const k = idx(x, y);
      if (m[k + 3] < 60) return null;
      const lum = (0.3 * d[k] + 0.6 * d[k + 1] + 0.1 * d[k + 2]) / top;
      return Math.min(1, 0.06 + 1.7 * lum ** 1.15);
    };
    const colAt = (x: number, y: number): [number, number, number] => {
      const k = idx(x, y),
        mx = Math.max(d[k], d[k + 1], d[k + 2], 1),
        f = Math.min(3, 235 / mx);
      return [Math.round(d[k] * f), Math.round(d[k + 1] * f), Math.round(d[k + 2] * f)];
    };
    const old = this.digits;
    const P: Digit[] = [];
    this.pairs = [];
    this.columns = [];
    const cw = fsRatio * 0.78,
      rh = fsRatio * 1.02;
    let c = 0;
    for (let x = -0.5; x <= 0.5; x += cw, c++) {
      this.columns.push({ x, head: this.rand(), speed: 0.12 + this.rand() * 0.22, tail: 0.12 + this.rand() * 0.2 });
      let prev = -1;
      for (let y = -0.5; y <= 0.5; y += rh) {
        const shade = shadeAt(x, y);
        if (shade === null) {
          prev = -1;
          continue;
        }
        const i = P.length;
        P.push({
          fx: x,
          fy: y,
          shade,
          c,
          x,
          y,
          z: 0,
          vx: 0,
          vy: 0,
          vz: 0,
          rgb: colAt(x, y),
          bit: this.rand() < 0.5 ? 0 : 1,
          k: this.rand(),
          dir: [0, 0, 0],
        });
        if (prev >= 0) this.pairs.push([prev, i]); // a column's digits are joined: strands in the orb
        prev = i;
      }
    }
    if (old.length && P.length && (this.shown === "task" || this.shown === "finish"))
      P.forEach((p, i) => {
        const q = old[Math.floor((i * old.length) / P.length)];
        Object.assign(p, { x: q.x, y: q.y, z: q.z, vx: q.vx, vy: q.vy, vz: q.vz });
      });
    const N = P.length; // a fixed spot on the orb for every digit (golden-angle sphere)
    P.forEach((p, i) => {
      const yy = 1 - (2 * (i + 0.5)) / N,
        rr = Math.sqrt(1 - yy * yy),
        a = i * 2.39996;
      p.dir = [rr * Math.cos(a), yy, rr * Math.sin(a)];
    });
    this.digits = P;
  }

  /**
   * Whether the idle face (a plain one also while it works) has settled: nothing changes any more, so it need not be
   * drawn again until something wakes it (a new state, the voice, a resize). The orb alone never settles (it turns).
   */
  get settled(): boolean {
    return (
      !this.orbOnly &&
      (this.plain
        ? (this.shown === "idle" || this.shown === "task") && this.wanted === this.shown
        : this.shown === "idle" && this.wanted === "idle") &&
      this.picA >= 1 &&
      this.rainS < 0.01 &&
      this.moveS < 0.001 &&
      Math.abs(this.nearS - 1) < 0.0005 &&
      this.eyeS.every((v, i) => Math.abs(v - this.eyeTarget(i, this.now)) < 0.002) &&
      (this.plain || !this.pose.moving)
    );
  }

  /** The body's shape now: scale x, scale y and a lift (face units, negative = up). */
  body(t: number): [number, number, number] {
    let sx = 1,
      sy = 1,
      lift = 0;
    if (this.motion === "breath") {
      const b = breath(t) * this.moveS;
      sx = 1 + 0.012 * b;
      sy = 1 + 0.022 * b;
      lift = -0.008 * b;
    } else {
      sx = sy = 1 + 0.02 * Math.sin(t * 1.6) * this.moveS;
    }
    return [sx * this.nearS, sy * this.nearS, lift];
  }

  /** Each eye's light for the state: idle steady and dim, talking uneven with the voice, listening a flicker. */
  eyeTarget(i: number, t: number): number {
    if (this.shown === "idle") return 0.45;
    if (this.shown === "listen") return 0.75 + 0.25 * Math.sin(t * 2.2) + 0.2 * Math.sin(t * 9);
    if (this.shown === "talk") {
      const n =
        0.5 * Math.sin(t * 5.3 + i * 1.7) + 0.3 * Math.sin(t * 11.9 + i * 0.6) + 0.2 * Math.sin(t * 2.1 + i * 2.3);
      return 0.62 + 0.28 * n + 0.35 * this.voice;
    }
    return 0.75;
  }

  private orbTarget(p: Digit, t: number, since: number): [number, number, number] {
    const [dx, dy, dz] = p.dir;
    const only = this.orbOnly;
    // alone the orb fills its box; it is calm while idle and swells with the voice while talking
    let r = only ? 0.36 : 0.27;
    const amp = only ? 0.01 + 0.025 * this.liveS + 0.03 * this.voice : 0.035;
    for (const [wx, wy, wz, f, sp, ph] of this.waves)
      r += amp * Math.sin((dx * wx + dy * wy + dz * wz) * f + t * sp * 2 + ph);
    r *= 1 + 0.05 * Math.sin(t * 2.4) * (only ? this.liveS : 1);
    if (only) r *= (1 + 0.05 * breath(t) * this.moveS + 0.12 * this.voice) * this.nearS;
    let out = 0;
    for (const b of this.bursts) {
      const dot = dx * b.d[0] + dy * b.d[1] + dz * b.d[2];
      if (dot > b.w) {
        const age = (t - b.t) / b.len,
          env = Math.sin(Math.PI * Math.min(1, age));
        out += ((env * b.amp * (dot - b.w)) / (1 - b.w)) * (0.6 + 0.8 * p.k);
      }
    }
    // bursts reach out but stay in the box (alone, only the bursts are held back, so the orb keeps its size)
    if (only) r += 0.15 * Math.tanh(out / 0.15);
    else r = 0.42 * Math.tanh((r + out) / 0.42);
    const core = 0.03;
    if (!only) r = core + (r - core) * ease(since / 0.9);
    const a = this.spin,
      ca = Math.cos(a),
      sa = Math.sin(a),
      tilt = 0.35;
    const x = dx * r * ca - dz * r * sa,
      z = dx * r * sa + dz * r * ca,
      y = dy * r;
    return [x, y * Math.cos(tilt) - z * Math.sin(tilt), y * Math.sin(tilt) + z * Math.cos(tilt)];
  }

  private faceTarget(p: Digit, t: number): [number, number, number] {
    const x = p.fx;
    let y = p.fy;
    if (this.shown === "talk" && !this.plain) {
      const [ym, yc, hw] = this.profile.jaw;
      const w =
        Math.max(0, 1 - Math.abs(x - this.profile.mouthX) / hw) *
        ease((y - ym) / 0.01) *
        (y < yc ? 1 : Math.max(0, 1 - (y - yc) / 0.04));
      y += w * 0.03 * this.voice;
    }
    const [sx, sy, lift] = this.body(t);
    return [x * sx, y * sy + lift, this.shown === "listen" ? 0.03 * Math.sin(Math.hypot(x, y) * 28 - t * 6) : 0];
  }

  /** Moves everything on to time `t` (seconds) with the voice `voice` (0..1, used while talking). */
  step(t: number, voice = 0, heard = 0): void {
    const dt = Math.max(0, Math.min(0.05, t - this.lastT));
    this.lastT = t;
    this.now = t;
    if (this.shown === "finish" && t - this.phaseAt > FINISH_SECONDS)
      this.show(this.wanted === "task" ? "task" : this.wanted);
    const since = t - this.phaseAt;
    this.voice = this.shown === "talk" ? Math.max(0, Math.min(1, voice)) : 0;
    this.pose.step(t, dt, {
      state: this.shown,
      voice: this.voice,
      heard: this.shown === "listen" ? Math.max(0, Math.min(1, heard)) : 0,
      thinking: this.thinking,
    });
    const k = Math.min(1, dt * 2.5);
    const busy = this.shown !== "idle" && !this.plain;
    this.moveS += ((this.shown === "talk" && this.breathes && !this.plain ? 1 : 0) - this.moveS) * k; // only talking moves the body
    this.nearS += ((this.shown === "listen" && !this.plain ? 1.07 : 1) - this.nearS) * Math.min(1, dt * 2); // listening comes closer
    this.liveS += ((this.shown === "idle" ? 0 : 1) - this.liveS) * k;
    this.rainS += ((busy ? 1 : 0) - this.rainS) * k;
    // the orb turns: slowly while idle, quicker in a task
    const turn = !this.orbOnly ? 0.35 : this.shown === "task" ? 0.5 : 0.06 + 0.24 * this.liveS;
    this.spin += turn * dt;
    for (let i = 0; i < this.profile.eyes.length; i++)
      this.eyeS[i] += (this.eyeTarget(i, t) - this.eyeS[i]) * Math.min(1, dt * (this.shown === "talk" ? 14 : 4));
    if (this.shown === "task" && t > this.nextBurst && since > 1.2) {
      const a = this.rand() * 6.28,
        b = Math.acos(2 * this.rand() - 1);
      this.bursts.push({
        d: [Math.sin(b) * Math.cos(a), Math.cos(b), Math.sin(b) * Math.sin(a)],
        w: 0.72 + this.rand() * 0.2,
        amp: 0.14 + this.rand() * 0.22,
        t,
        len: 1.4 + this.rand() * 1.2,
      });
      this.nextBurst = t + 0.6 + this.rand() * 1.4;
    }
    this.bursts = this.bursts.filter((b) => t - b.t < b.len);
    const form = this.form;
    if (form === "bang" && !this.banged) {
      for (const p of this.digits) {
        const s = 0.09 + 0.12 * p.k;
        p.vx = p.dir[0] * s;
        p.vy = p.dir[1] * s;
        p.vz = p.dir[2] * s * 0.3;
      }
      this.banged = true;
    }
    if (form !== "bang") this.banged = false;
    // Only the moving forms need the digits; in a still face they wait at their places.
    const digitsMove = form !== "face" || this.picA < 1 || this.shown === "finish";
    if (digitsMove) {
      const spring = form === "face" ? (this.shown === "finish" ? 0.05 : 0.08) : form === "point" ? 0.2 : 0.1;
      const damp = form === "bang" ? 0.97 : 0.8;
      for (const p of this.digits) {
        if (form !== "bang") {
          const [tx, ty, tz] =
            form === "face"
              ? this.faceTarget(p, t)
              : form === "orb"
                ? this.orbTarget(p, t, since - 0.5)
                : form === "core"
                  ? ([p.dir[0] * 0.03, p.dir[1] * 0.03, p.dir[2] * 0.03] as [number, number, number])
                  : ([p.dir[0] * 0.01, p.dir[1] * 0.01, 0] as [number, number, number]);
          p.vx += (tx - p.x) * spring;
          p.vy += (ty - p.y) * spring;
          p.vz += (tz - p.z) * spring;
        }
        p.vx *= damp;
        p.vy *= damp;
        p.vz *= damp;
        p.x += p.vx;
        p.y += p.vy;
        p.z += p.vz;
      }
    }
    // the picture shows in the face form; after a task it fades back in once the digits have settled
    const picOn = !this.orbOnly && form === "face" && !(this.shown === "finish" && since < 1.9);
    this.picA = picOn ? Math.min(1, this.picA + dt * 2.2) : 0;
    // matrix rain: quick while talking; while idle it fades out and then stops, so the idle face is still
    const rain = !busy ? (this.rainS > 0.01 ? 0.6 : 0) : this.shown === "talk" ? 1.6 + this.voice : 1;
    for (const c of this.columns) {
      c.head += c.speed * rain * dt;
      if (c.head > 1.3) {
        c.head = -0.2 - this.rand() * 0.4;
        c.speed = 0.12 + this.rand() * 0.22;
      }
    }
    if (form !== "face") for (const p of this.digits) if (this.rand() < 0.02) p.bit = p.bit ? 0 : 1;
  }

  /**
   * Paints one frame. `w` x `h` is the box in canvas units (the caller scales for the screen's pixel ratio), `img` the
   * face picture. The face fills the shorter side.
   */
  draw(g: CanvasRenderingContext2D, w: number, h: number, img: CanvasImageSource & { width: number }): void {
    const cx = w / 2,
      cy = h * 0.49,
      S = Math.min(w, h * 1.05) * 0.92,
      FS = Math.max(4, S * this.fsRatio);
    const form = this.form;
    // the orb leaves short trails: the last frame fades out instead of being wiped
    if (form === "face" && this.picA > 0.5) g.clearRect(0, 0, w, h);
    else {
      g.globalCompositeOperation = "destination-out";
      g.fillStyle = form === "face" ? "rgba(0,0,0,0.4)" : "rgba(0,0,0,0.67)";
      g.fillRect(0, 0, w, h);
      g.globalCompositeOperation = "source-over";
    }
    const pr = this.digits.map((p) => {
      const depth = 1 / (1.2 - Math.max(-0.5, Math.min(0.5, p.z)) * 0.7);
      return [cx + p.x * S * depth, cy + p.y * S * depth, depth];
    });
    if (form !== "face") {
      const maxLen = S * 0.06;
      g.lineWidth = Math.max(0.4, S / 1200);
      g.strokeStyle = "rgba(255,180,90,0.2)";
      g.beginPath();
      for (const [i, j] of this.pairs) {
        const A = pr[i],
          B = pr[j],
          dx = A[0] - B[0],
          dy = A[1] - B[1];
        if (dx * dx + dy * dy < maxLen * maxLen) {
          g.moveTo(A[0], A[1]);
          g.lineTo(B[0], B[1]);
        }
      }
      g.stroke();
    }
    if (this.picA > 0) {
      if (this.plain || !this.pose.moving || !this.drawTurned(g, img, cx, cy, S)) this.drawPicture(g, img, cx, cy, S);
    }
    const digitsA = 1 - this.picA;
    if (digitsA <= 0.01) return;
    g.textAlign = "center";
    g.textBaseline = "middle";
    let font = 0;
    for (let i = 0; i < this.digits.length; i++) {
      const p = this.digits[i],
        [x, y, depth] = pr[i];
      let a: number;
      if (form === "face") {
        const c = this.columns[p.c],
          behind = c.head - (p.fy + 0.5);
        const tail = behind >= 0 && behind < c.tail ? 1 - behind / c.tail : 0;
        a = p.shade * (0.8 + 0.4 * tail) + (behind >= 0 && behind < 0.012 ? 0.5 : 0);
      } else {
        // alone (small places) the digits are brighter, so a small orb still reads
        a =
          (this.orbOnly ? 0.6 + 0.4 * p.k : 0.35 + 0.55 * p.k) * (0.5 + 0.5 * depth) +
          (form === "point" || form === "core" ? 0.4 : 0);
      }
      const fs = Math.round(FS * depth);
      if (fs !== font) {
        g.font = `${fs}px "JetBrains Mono", Menlo, monospace`;
        font = fs;
      }
      const [r, gg, b] = p.rgb;
      g.fillStyle = `rgba(${r},${gg},${b},${(Math.min(1, a) * digitsA).toFixed(2)})`;
      g.fillText(String(p.bit), x, y);
    }
  }

  /**
   * The face with the head turned: the whole face (picture, jaw, rain, eyes) is painted on a hidden layer the size of
   * the canvas, then copied through a grid of triangles whose corners sit where `headPoint` puts them. False when no
   * layer can be made (no page), so the caller draws the face the plain way.
   */
  private drawTurned(
    g: CanvasRenderingContext2D,
    img: CanvasImageSource & { width: number },
    cx: number,
    cy: number,
    S: number,
  ): boolean {
    const out = g.canvas as HTMLCanvasElement | undefined;
    const doc = out?.ownerDocument;
    if (!out || !doc) return false;
    if (!this.layer) this.layer = doc.createElement("canvas");
    const L = this.layer;
    if (L.width !== out.width || L.height !== out.height) {
      L.width = out.width;
      L.height = out.height;
    }
    const lg = L.getContext("2d");
    if (!lg) return false;
    const m = g.getTransform();
    const dpr = m.a || 1;
    lg.setTransform(1, 0, 0, 1, 0, 0);
    lg.clearRect(0, 0, L.width, L.height);
    lg.setTransform(dpr, 0, 0, dpr, 0, 0);
    lg.imageSmoothingQuality = "high";
    this.drawPicture(lg, img, cx, cy, S);

    const size = S * D0,
      { yaw, pitch, roll } = this.pose,
      n = this.warpCells,
      lo = -0.56,
      step = 1.12 / n;
    // the grid's corners: where they are on the layer (pixels) and where they go on the canvas
    const src: number[] = [],
      dst: number[] = [];
    for (let j = 0; j <= n; j++)
      for (let i = 0; i <= n; i++) {
        const u = lo + i * step,
          v = lo + j * step;
        const [x, y] = headPoint(u, v, yaw, pitch, roll, this.profile);
        src.push((cx + u * size) * dpr, (cy + v * size) * dpr);
        dst.push(cx + x * size, cy + y * size);
      }
    const at = (i: number, j: number) => (j * (n + 1) + i) * 2;
    for (let j = 0; j < n; j++)
      for (let i = 0; i < n; i++) {
        const a = at(i, j),
          b = at(i + 1, j),
          c = at(i, j + 1),
          d = at(i + 1, j + 1);
        this.tri(g, L, src, dst, a, b, c);
        this.tri(g, L, src, dst, b, d, c);
      }
    return true;
  }

  /** Copies one triangle of the layer onto the canvas (an affine map, clipped a hair wider so no seams show). */
  private tri(
    g: CanvasRenderingContext2D,
    L: HTMLCanvasElement,
    s: number[],
    d: number[],
    p: number,
    q: number,
    r: number,
  ): void {
    const sx0 = s[p],
      sy0 = s[p + 1],
      sx1 = s[q],
      sy1 = s[q + 1],
      sx2 = s[r],
      sy2 = s[r + 1];
    const dx0 = d[p],
      dy0 = d[p + 1],
      dx1 = d[q],
      dy1 = d[q + 1],
      dx2 = d[r],
      dy2 = d[r + 1];
    const den = (sx1 - sx0) * (sy2 - sy0) - (sx2 - sx0) * (sy1 - sy0);
    if (!den) return;
    const a = ((dx1 - dx0) * (sy2 - sy0) - (dx2 - dx0) * (sy1 - sy0)) / den,
      b = ((dy1 - dy0) * (sy2 - sy0) - (dy2 - dy0) * (sy1 - sy0)) / den,
      c = ((dx2 - dx0) * (sx1 - sx0) - (dx1 - dx0) * (sx2 - sx0)) / den,
      dd = ((dy2 - dy0) * (sx1 - sx0) - (dy1 - dy0) * (sx2 - sx0)) / den;
    const e = dx0 - a * sx0 - c * sy0,
      f = dy0 - b * sx0 - dd * sy0;
    const mx = (dx0 + dx1 + dx2) / 3,
      my = (dy0 + dy1 + dy2) / 3;
    const grow = (x: number, y: number): [number, number] => {
      const vx = x - mx,
        vy = y - my,
        l = Math.hypot(vx, vy) || 1;
      return [x + (vx / l) * 0.6, y + (vy / l) * 0.6];
    };
    g.save();
    g.beginPath();
    g.moveTo(...grow(dx0, dy0));
    g.lineTo(...grow(dx1, dy1));
    g.lineTo(...grow(dx2, dy2));
    g.closePath();
    g.clip();
    g.transform(a, b, c, dd, e, f);
    g.drawImage(L, 0, 0);
    g.restore();
  }

  /**
   * The picture at about the size it is drawn (screen pixels), shrunk in halving steps with smoothing. Drawn straight
   * from 1024 into a small face, the shrinking was left to the web engine: the Mac's averaged it (clear, but dull),
   * Linux's picked single pixels (true colour, but noisy, the eyes lost). The copy keeps the picture's own colours, so
   * a small face looks like the big one (owner 2026-12-21: a boost here made the sidebar's face far more orange than
   * the big face, which is drawn from the picture itself). The picture itself when it is drawn near its own size or
   * no page is there.
   */
  private scaled(
    g: CanvasRenderingContext2D,
    img: CanvasImageSource & { width: number },
    size: number,
  ): CanvasImageSource & { width: number } {
    const dpr = g.getTransform().a || 1;
    const want = Math.ceil((size * dpr) / 16) * 16; // in steps, so a small change of size keeps the copy
    if (want * 1.5 >= img.width) return img;
    if (this.shrunk && this.shrunk.img === img && this.shrunk.px === want) return this.shrunk.canvas;
    const doc = (g.canvas as HTMLCanvasElement | undefined)?.ownerDocument;
    if (!doc) return img;
    let src: CanvasImageSource = img,
      w = img.width;
    let out: HTMLCanvasElement | null = null;
    while (w > want) {
      w = Math.max(want, Math.round(w / 2));
      const n = doc.createElement("canvas");
      n.width = n.height = w;
      const ng = n.getContext("2d");
      if (!ng) return img;
      ng.imageSmoothingEnabled = true;
      ng.imageSmoothingQuality = "high";
      ng.drawImage(src, 0, 0, w, w);
      src = out = n;
    }
    if (!out) return img;
    this.shrunk = { img, px: want, canvas: out };
    return out;
  }

  private drawPicture(
    g: CanvasRenderingContext2D,
    img: CanvasImageSource & { width: number },
    cx: number,
    cy: number,
    S: number,
  ): void {
    const t = this.now,
      alpha = this.picA,
      voice = this.voice;
    img = this.scaled(g, img, S * D0);
    const [sx, sy, lift] = this.body(t);
    g.save();
    g.translate(cx, cy + lift * S * D0);
    g.scale(sx, sy);
    g.translate(-cx, -cy);
    const size = S * D0,
      x0 = cx - size / 2,
      y0 = cy - size / 2,
      iw = img.width;
    const P2 = (u: number) => u + 0.5;
    g.globalAlpha = alpha;
    g.drawImage(img, x0, y0, size, size);
    if (voice > 0.02 && !this.plain) {
      // the jaw: below the mouth line it drops and a dark gap opens
      const [ym, yc, hw] = this.profile.jaw,
        mx = cx + this.profile.mouthX * size,
        drop = voice * 0.03 * size;
      const top = y0 + P2(ym) * size,
        bot = y0 + P2(yc + 0.05) * size,
        half = hw * size;
      g.save();
      g.beginPath();
      g.ellipse(mx, top, half, bot - top + drop, 0, 0, Math.PI);
      g.clip();
      g.fillStyle = "rgb(3,6,8)";
      g.fillRect(mx - half, top, half * 2, bot - top + drop + 2);
      g.drawImage(img, x0, y0 + drop, size, size);
      const gr = g.createLinearGradient(0, top, 0, top + drop * 1.6);
      gr.addColorStop(0, "rgba(3,6,8,0.95)");
      gr.addColorStop(1, "rgba(3,6,8,0)");
      g.fillStyle = gr;
      g.fillRect(mx - half, top, half * 2, drop * 1.6);
      g.restore();
    }
    g.globalCompositeOperation = "lighter"; // matrix rain: a bright head runs down each column
    const cwF = this.fsRatio * 0.78; // the same columns as the digits
    for (const c of this.columns) {
      const u0 = P2(c.x - cwF / 2),
        segs = 4;
      for (let k = 0; k < segs; k++) {
        const v1 = c.head - (c.tail * k) / segs,
          v0 = c.head - (c.tail * (k + 1)) / segs;
        if (v1 < 0 || v0 > 1) continue;
        const a0 = Math.max(0, v0),
          a1 = Math.min(1, v1);
        if (a1 <= a0) continue;
        g.globalAlpha = alpha * this.rainGain * this.rainS * (k === 0 ? 0.55 : 0.45 * (1 - k / segs));
        g.drawImage(
          img,
          u0 * iw,
          a0 * iw,
          cwF * iw,
          (a1 - a0) * iw,
          x0 + u0 * size,
          y0 + a0 * size,
          cwF * size,
          (a1 - a0) * size,
        );
      }
    }
    this.profile.eyes.forEach(([ex, ey], i) => {
      // the eyes: a soft halo and an almond-shaped bright core
      const pulse = Math.min(1.1, this.eyeS[i] * this.eyeBoost);
      const X = cx + ex * size,
        Y = cy + ey * size,
        R = size * 0.09;
      const halo = g.createRadialGradient(X, Y, 0, X, Y, R);
      halo.addColorStop(0, `rgba(255,220,130,${0.9 * pulse})`);
      halo.addColorStop(0.3, `rgba(255,170,60,${0.4 * pulse})`);
      halo.addColorStop(1, "rgba(255,140,40,0)");
      g.globalAlpha = alpha;
      g.fillStyle = halo;
      g.fillRect(X - R, Y - R, R * 2, R * 2);
      g.save();
      g.translate(X, Y);
      g.scale(1, 0.55);
      const core = g.createRadialGradient(0, 0, 0, 0, 0, size * 0.032);
      core.addColorStop(0, `rgba(255,250,225,${Math.min(1, 0.95 * pulse)})`);
      core.addColorStop(0.6, `rgba(255,205,100,${0.6 * pulse})`);
      core.addColorStop(1, "rgba(255,170,60,0)");
      g.fillStyle = core;
      g.beginPath();
      g.arc(0, 0, size * 0.032, 0, Math.PI * 2);
      g.fill();
      g.restore();
    });
    g.globalCompositeOperation = "source-over";
    g.globalAlpha = 1;
    g.restore();
  }
}

/** Milliseconds between frames while the face is idle and quiet (20 frames a second; the engine's step is 0.05 s). */
export const CALM_FRAME_MS = 50;

/** Milliseconds between frames of a plain face (10 a second: only its eyes move). */
export const PLAIN_FRAME_MS = 100;

/**
 * Whether a screen frame at `ms` is drawn: every frame while something happens, one each `gap` ms while calm (about 20
 * a second; a plain face 10).
 */
export function drawFrame(calm: boolean, ms: number, drawnAt: number, gap = CALM_FRAME_MS): boolean {
  return !calm || ms - drawnAt >= gap - 2;
}
