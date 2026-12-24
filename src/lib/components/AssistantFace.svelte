<script lang="ts">
  /**
   * The assistant's face (face a, PLAN-ASSISTANT 4) on a transparent canvas that fills its box. `state` is what the
   * assistant is doing (idle, talk, listen, task); leaving a task plays the finish (squeeze, bang, back to the face) by
   * itself. `level` is its own voice while talking (0..1). `orbOnly` shows only the orb of digits, never the picture
   * (small places, where a jaguar is too small to read). `small` tunes the full face for a small tile (the sidebar):
   * fewer, bigger digits, slightly brighter eyes (the sidebar and the flying face, owner 2026-12-21: alike and clear). The head turns and nods a little with the conversation (6d): `heard` is
   * the user's voice while it listens, `thinking` the moment before it answers. The drawing stops while the window or the face is hidden,
   * and once the idle face has settled (nothing moves, so nothing is drawn until a state, the voice or a resize wakes
   * it); only still frames are drawn when the system asks for reduced motion.
   */
  import { onMount } from "svelte";
  import {
    drawFrame,
    FaceEngine,
    PLAIN_FRAME_MS,
    type FaceMotion,
    type FaceShape,
    type FaceState,
  } from "$lib/assistant/faceEngine";
  import { ownFace } from "$lib/assistant/ownFace.svelte";

  let {
    state = "idle",
    level = 0,
    motion = "breath",
    orbOnly = false,
    small = false,
    heard = 0,
    thinking = false,
    plain = false,
    breathe = true,
  }: {
    state?: FaceState;
    level?: number;
    motion?: FaceMotion;
    orbOnly?: boolean;
    small?: boolean;
    /** The user's voice while it listens (0..1): the head nods when they pause. */
    heard?: number;
    /** Thinking about an answer: the head glances up and aside. */
    thinking?: boolean;
    /** Only the eyes live (a bigger face shows elsewhere): drawn 10 times a second at most, still while idle or working. */
    plain?: boolean;
    /** The body breathes while talking (off for the sidebar's face: no CPU for it). */
    breathe?: boolean;
  } = $props();

  const engine = new FaceEngine();
  let canvas: HTMLCanvasElement;
  let img: HTMLImageElement | null = null;
  let shape: FaceShape | null = null;
  let w = 0,
    h = 0,
    builtFor = 0;
  let frameId = 0;
  const t0 = performance.now();
  let inView = true,
    pageShown = true;
  let still = false;

  $effect(() => {
    engine.want(state);
    if (still) paintStill();
    else wake();
  });
  // the voice, the user's voice or thinking wakes a settled face
  $effect(() => {
    if (level >= 0.02 || heard >= 0.02 || thinking) wake();
  });
  $effect(() => {
    engine.motion = motion;
  });
  $effect(() => {
    engine.orbOnly = orbOnly;
  });
  $effect(() => {
    engine.thinking = thinking;
  });
  $effect(() => {
    engine.breathes = breathe;
    engine.plain = plain;
    wake();
    engine.rainGain = small ? 0.35 : 1;
    engine.eyeBoost = small ? 1.3 : 1;
    engine.warpCells = small ? 9 : 14;
  });

  /** The picture's pixels at 200 x 200, slightly blurred so its own small digits melt into the light. */
  function readShape(im: HTMLImageElement): FaceShape {
    const n = 200;
    const read = (blur: string) => {
      const c = document.createElement("canvas");
      c.width = c.height = n;
      const o = c.getContext("2d")!;
      o.filter = blur;
      o.drawImage(im, 0, 0, n, n);
      return o.getImageData(0, 0, n, n).data;
    };
    return { n, light: read("blur(1.5px)"), alpha: read("blur(1px)") };
  }

  /** Fits the canvas to its box at the screen's pixel ratio; rebuilds the digits when the face size changed. */
  function fit(): void {
    const r = canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    w = Math.max(1, r.width);
    h = Math.max(1, r.height);
    canvas.width = Math.round(w * dpr);
    canvas.height = Math.round(h * dpr);
    canvas.getContext("2d")!.setTransform(dpr, 0, 0, dpr, 0, 0);
    const S = Math.min(w, h * 1.05) * 0.92;
    if (shape && Math.abs(S - builtFor) > 1) {
      // small faces get relatively bigger digits (at least 5 px, 4 px for the orb alone, 6.5 px in a small tile), so it stays readable and light
      engine.orbOnly = orbOnly;
      engine.build(shape, Math.max(1 / 74, (small ? 6.5 : orbOnly ? 4 : 5) / S));
      builtFor = S;
    }
  }

  function paint(): void {
    const g = canvas.getContext("2d")!;
    // high-quality shrinking: the default (low) makes a small face grainy
    g.imageSmoothingQuality = "high";
    if (img && shape) engine.draw(g, w, h, img);
  }

  /** Reduced motion: settle the new state at once and draw it still. */
  function paintStill(): void {
    if (!img) return;
    const t = (performance.now() - t0) / 1000;
    for (let i = 0; i < 180; i++) engine.step(t + i / 60, 0);
    paint();
  }

  /** Idle and quiet: while it settles (the rain fading out) 20 frames a second are enough; settled, none at all. */
  const calm = () => engine.shown === "idle" && engine.wanted === "idle" && level < 0.02 && heard < 0.02 && !thinking;
  let drawnAt = 0;

  function loop(ms: number): void {
    frameId = 0;
    if (!running()) return;
    // a plain face only moves its eyes: 10 frames a second are enough in every state
    if (engine.plain ? drawFrame(true, ms, drawnAt, PLAIN_FRAME_MS) : drawFrame(calm(), ms, drawnAt)) {
      drawnAt = ms;
      engine.step((ms - t0) / 1000, level, heard);
      paint();
      // settled while idle: this frame stays on the canvas, nothing more to draw until something wakes it
      if ((engine.plain || calm()) && engine.settled) return;
    }
    frameId = requestAnimationFrame(loop);
  }

  const running = () => inView && pageShown && !still && !!img;
  function wake(): void {
    if (running() && !frameId) frameId = requestAnimationFrame(loop);
  }

  /** Loads a face picture (Jagnar's own or the user's, PLAN-ASSISTANT 8); a later one wins if two overlap. */
  let mounted = false,
    loading = "";
  function load(src: string): void {
    loading = src;
    const im = new Image();
    im.onload = () => {
      if (loading !== src) return;
      engine.profile = ownFace.profile;
      shape = readShape(im);
      img = im;
      builtFor = 0;
      fit();
      if (still) paintStill();
      else wake();
    };
    im.src = src;
  }
  // the face in use changed (in this window or another one)
  $effect(() => {
    const src = ownFace.url;
    void ownFace.profile;
    if (mounted && src !== loading) load(src);
    else if (mounted) engine.profile = ownFace.profile;
  });

  onMount(() => {
    const reduce = window.matchMedia("(prefers-reduced-motion: reduce)");
    still = reduce.matches;
    engine.pose.amount = still ? 0 : small ? 0.6 : 1;
    const onReduce = () => {
      still = reduce.matches;
      engine.pose.amount = still ? 0 : small ? 0.6 : 1;
      if (still) paintStill();
      else wake();
    };
    reduce.addEventListener("change", onReduce);
    const onVis = () => {
      pageShown = !document.hidden;
      wake();
    };
    document.addEventListener("visibilitychange", onVis);
    const ro = new ResizeObserver(() => {
      fit();
      if (still || !frameId) paint();
    });
    ro.observe(canvas);
    const io = new IntersectionObserver((es) => {
      inView = es.some((e) => e.isIntersecting);
      wake();
    });
    io.observe(canvas);
    mounted = true;
    load(ownFace.url);
    return () => {
      if (frameId) cancelAnimationFrame(frameId);
      reduce.removeEventListener("change", onReduce);
      document.removeEventListener("visibilitychange", onVis);
      ro.disconnect();
      io.disconnect();
    };
  });
</script>

<canvas bind:this={canvas} class="face" aria-hidden="true"></canvas>

<style>
  .face {
    display: block;
    width: 100%;
    height: 100%;
  }
</style>
