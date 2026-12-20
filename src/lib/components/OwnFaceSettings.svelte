<script lang="ts">
  /**
   * PLAN-ASSISTANT 8: "Use your own face". A ready prompt for Gemini (copy it, open Gemini), then the picture Gemini
   * made: the black background is cut away and the bust framed (no model), the preview says why a picture does not
   * fit, the user taps the two eyes and the mouth once, and the face is used everywhere Jagnar shows (sidebar, layer,
   * own window, floating face). "Back to Jagnar's face" undoes it.
   * PLAN-ASSISTANT 9: or, offline, any photo: the user marks the subject (an oval plus an add/erase brush), Jagnar
   * restyles it into a gold digit bust on black (faceRestyle.ts), and it goes through the same cut, taps and save.
   */
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { cutOut } from "$lib/assistant/faceCutout";
  import { FACE_PROMPT, profileFromTaps, type Point } from "$lib/assistant/faceProfile";
  import { ownFace } from "$lib/assistant/ownFace.svelte";
  import { defaultOval, restyle, softenMask, type Oval } from "$lib/assistant/faceRestyle";

  /** The saved face's size (square, pixels). */
  const OUT = 1024;
  /** Bigger pictures are read at this size at most (enough for the face, quick to cut). */
  const READ_MAX = 1024;
  const TAP_WORDS = [
    "Tap the eye on the left",
    "Tap the eye on the right",
    "Tap the middle of the mouth, where the lips meet",
  ];

  let copied = $state(false);
  let busy = $state(false);
  let problems = $state<string[]>([]);
  let warnings = $state<string[]>([]);
  let preview = $state("");
  let taps = $state<Point[]>([]);
  let error = $state("");
  let framed: HTMLCanvasElement | null = null;
  let input: HTMLInputElement;

  async function copy(): Promise<void> {
    await navigator.clipboard.writeText(FACE_PROMPT).catch(() => {});
    copied = true;
    setTimeout(() => (copied = false), 1800);
  }

  function clear(): void {
    problems = [];
    warnings = [];
    preview = "";
    taps = [];
    error = "";
    framed = null;
  }

  /** Reads a picture into a canvas at most READ_MAX on its longer side. */
  async function readPicture(file: File): Promise<HTMLCanvasElement> {
    const bmp = await createImageBitmap(file);
    const k = Math.min(1, READ_MAX / Math.max(bmp.width, bmp.height));
    const src = document.createElement("canvas");
    src.width = Math.max(1, Math.round(bmp.width * k));
    src.height = Math.max(1, Math.round(bmp.height * k));
    src.getContext("2d", { willReadFrequently: true })!.drawImage(bmp, 0, 0, src.width, src.height);
    bmp.close();
    return src;
  }

  /** Reads the chosen picture, cuts the background away and frames it. */
  async function pick(file: File | undefined): Promise<void> {
    clear();
    if (!file) return;
    busy = true;
    try {
      useCut(await readPicture(file));
    } catch (e) {
      error = `Could not read the picture: ${e instanceof Error ? e.message : String(e)}`;
    } finally {
      busy = false;
      if (input) input.value = "";
    }
  }

  /**
   * The cut-out, the checks and the framing of a picture with a dark background (a Gemini picture or the offline
   * restyle); then the preview for the taps.
   */
  function useCut(src: HTMLCanvasElement): void {
    const w = src.width,
      h = src.height;
    const g = src.getContext("2d", { willReadFrequently: true })!;
    const px = g.getImageData(0, 0, w, h);
    const r = cutOut(px);
    problems = r.problems;
    warnings = r.warnings;
    if (!r.frame) return;
    for (let i = 0; i < w * h; i++) px.data[i * 4 + 3] = r.alpha[i];
    g.putImageData(px, 0, 0);
    const out = document.createElement("canvas");
    out.width = out.height = OUT;
    const o = out.getContext("2d")!;
    o.imageSmoothingQuality = "high";
    const f = r.frame;
    o.drawImage(src, f.x, f.y, f.size, f.size, 0, 0, OUT, OUT);
    framed = out;
    preview = out.toDataURL("image/png");
  }

  // ---- PLAN-ASSISTANT 9: a face from any photo, offline (mark the subject, then the restyle) ----

  type Tool = "move" | "add" | "erase";
  interface Stroke {
    add: boolean;
    /** Brush radius in the photo's pixels. */
    r: number;
    pts: [number, number][];
  }
  /** The marking view's size (square, CSS pixels). */
  const VIEW = 260;

  let photo = $state.raw<HTMLCanvasElement | null>(null);
  let photoInput: HTMLInputElement;
  let markCanvas = $state<HTMLCanvasElement | null>(null);
  let marking = $state(false);
  let oval = $state<Oval>({ cx: 0, cy: 0, rx: 1, ry: 1 });
  let strokes = $state<Stroke[]>([]);
  let tool = $state<Tool>("move");
  /** Brush size as a share of the photo's longer side. */
  let brush = $state(0.04);
  let drag: { x: number; y: number; cx: number; cy: number } | null = null;

  async function pickPhoto(file: File | undefined): Promise<void> {
    clear();
    marking = false;
    if (!file) return;
    busy = true;
    try {
      photo = await readPicture(file);
      oval = defaultOval(photo.width, photo.height);
      strokes = [];
      tool = "move";
      marking = true;
    } catch (e) {
      error = `Could not read the photo: ${e instanceof Error ? e.message : String(e)}`;
    } finally {
      busy = false;
      if (photoInput) photoInput.value = "";
    }
  }

  /** The marked area (white) on black, at `scale` of the photo's pixels. */
  function drawMask(g: CanvasRenderingContext2D, scale: number): void {
    if (!photo) return;
    g.fillStyle = "#000";
    g.fillRect(0, 0, photo.width * scale, photo.height * scale);
    g.fillStyle = "#fff";
    g.beginPath();
    g.ellipse(oval.cx * scale, oval.cy * scale, oval.rx * scale, oval.ry * scale, 0, 0, Math.PI * 2);
    g.fill();
    g.lineCap = g.lineJoin = "round";
    for (const s of strokes) {
      g.strokeStyle = g.fillStyle = s.add ? "#fff" : "#000";
      g.lineWidth = s.r * 2 * scale;
      g.beginPath();
      if (s.pts.length === 1) {
        g.arc(s.pts[0][0] * scale, s.pts[0][1] * scale, s.r * scale, 0, Math.PI * 2);
        g.fill();
      } else {
        s.pts.forEach(([x, y], i) => (i ? g.lineTo(x * scale, y * scale) : g.moveTo(x * scale, y * scale)));
        g.stroke();
      }
    }
  }

  /** How the photo sits in the marking view: its scale and offset (letterboxed). */
  function fitView(): { s: number; ox: number; oy: number } {
    const w = photo?.width ?? 1,
      h = photo?.height ?? 1;
    const s = VIEW / Math.max(w, h);
    return { s, ox: (VIEW - w * s) / 2, oy: (VIEW - h * s) / 2 };
  }

  // the marking view: the photo, darkened outside the marked area, and the oval's outline
  $effect(() => {
    const c = markCanvas;
    void [oval.cx, oval.cy, oval.rx, oval.ry, strokes.length, strokes.at(-1)?.pts.length, marking];
    if (!c || !photo || !marking) return;
    const dpr = window.devicePixelRatio || 1;
    c.width = c.height = Math.round(VIEW * dpr);
    const g = c.getContext("2d")!;
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.fillStyle = "#05080a";
    g.fillRect(0, 0, VIEW, VIEW);
    const { s, ox, oy } = fitView();
    g.drawImage(photo, ox, oy, photo.width * s, photo.height * s);
    const m = document.createElement("canvas");
    m.width = Math.max(1, Math.round(photo.width * s));
    m.height = Math.max(1, Math.round(photo.height * s));
    const mg = m.getContext("2d")!;
    drawMask(mg, s);
    // outside the mark: dark; the mark itself stays clear
    mg.globalCompositeOperation = "source-in";
    const veil = document.createElement("canvas");
    veil.width = m.width;
    veil.height = m.height;
    const vg = veil.getContext("2d")!;
    vg.fillStyle = "rgba(0,0,0,0.65)";
    vg.fillRect(0, 0, m.width, m.height);
    vg.globalCompositeOperation = "destination-out";
    vg.drawImage(markAlpha(m), 0, 0);
    g.drawImage(veil, ox, oy);
    g.strokeStyle = "rgba(255,200,100,0.9)";
    g.setLineDash([5, 4]);
    g.lineWidth = 1.5;
    g.beginPath();
    g.ellipse(ox + oval.cx * s, oy + oval.cy * s, oval.rx * s, oval.ry * s, 0, 0, Math.PI * 2);
    g.stroke();
  });

  /** The white-on-black mask as an alpha picture (white = opaque), for cutting the veil. */
  function markAlpha(m: HTMLCanvasElement): HTMLCanvasElement {
    const g = m.getContext("2d", { willReadFrequently: true })!;
    g.globalCompositeOperation = "source-over";
    const d = g.getImageData(0, 0, m.width, m.height);
    for (let i = 0; i < d.data.length; i += 4) {
      d.data[i + 3] = d.data[i];
      d.data[i] = d.data[i + 1] = d.data[i + 2] = 0;
    }
    g.putImageData(d, 0, 0);
    return m;
  }

  /** Where a pointer is on the photo, in its pixels. */
  function photoPoint(e: PointerEvent): [number, number] {
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    const { s, ox, oy } = fitView();
    const k = VIEW / r.width;
    return [((e.clientX - r.left) * k - ox) / s, ((e.clientY - r.top) * k - oy) / s];
  }

  function markDown(e: PointerEvent): void {
    if (!photo) return;
    (e.currentTarget as HTMLElement).setPointerCapture(e.pointerId);
    const [x, y] = photoPoint(e);
    if (tool === "move") drag = { x, y, cx: oval.cx, cy: oval.cy };
    else strokes = [...strokes, { add: tool === "add", r: brush * Math.max(photo.width, photo.height), pts: [[x, y]] }];
  }

  function markMove(e: PointerEvent): void {
    if (!e.buttons || !photo) return;
    const [x, y] = photoPoint(e);
    if (tool === "move" && drag) oval = { ...oval, cx: drag.cx + x - drag.x, cy: drag.cy + y - drag.y };
    else if (tool !== "move" && strokes.length) {
      const last = strokes[strokes.length - 1];
      strokes = [...strokes.slice(0, -1), { ...last, pts: [...last.pts, [x, y]] }];
    }
  }

  function markUp(): void {
    drag = null;
  }

  /** Oval size from a slider: a share of the photo's width or height. */
  function setOval(axis: "rx" | "ry", share: number): void {
    if (!photo) return;
    oval = { ...oval, [axis]: share * (axis === "rx" ? photo.width : photo.height) };
  }

  /** The restyle: the marked subject as a gold digit bust on black, then the same cut, framing and taps. */
  async function makeFace(): Promise<void> {
    if (!photo) return;
    busy = true;
    error = "";
    await new Promise((r) => setTimeout(r, 30)); // let "Working on the picture" show
    try {
      // worked at 1024 on the longer side (small photos are enlarged first, so the digits come out crisp)
      const k = OUT / Math.max(photo.width, photo.height);
      const w = Math.max(1, Math.round(photo.width * k)),
        h = Math.max(1, Math.round(photo.height * k));
      const work = document.createElement("canvas");
      work.width = w;
      work.height = h;
      const wg = work.getContext("2d", { willReadFrequently: true })!;
      wg.imageSmoothingQuality = "high";
      wg.drawImage(photo, 0, 0, w, h);
      const mc = document.createElement("canvas");
      mc.width = w;
      mc.height = h;
      const mg = mc.getContext("2d", { willReadFrequently: true })!;
      drawMask(mg, k);
      const md = mg.getImageData(0, 0, w, h).data;
      const mask = new Uint8ClampedArray(w * h);
      for (let i = 0; i < w * h; i++) mask[i] = md[i * 4];
      const soft = softenMask(mask, w, h, Math.max(2, Math.round(Math.min(w, h) / 250)));
      const px = wg.getImageData(0, 0, w, h);
      const res = restyle(px, soft);
      const out = document.createElement("canvas");
      out.width = w;
      out.height = h;
      const og = out.getContext("2d", { willReadFrequently: true })!;
      const img = og.createImageData(w, h);
      img.data.set(res.data);
      og.putImageData(img, 0, 0);
      marking = false;
      useCut(out);
    } catch (e) {
      error = `Could not make the face: ${e instanceof Error ? e.message : String(e)}`;
    } finally {
      busy = false;
    }
  }

  function cancelMark(): void {
    marking = false;
    photo = null;
    strokes = [];
  }

  function tap(e: MouseEvent): void {
    if (taps.length >= 3) return;
    const r = (e.currentTarget as HTMLElement).getBoundingClientRect();
    taps = [...taps, [(e.clientX - r.left) / r.width - 0.5, (e.clientY - r.top) / r.height - 0.5]];
  }

  async function save(): Promise<void> {
    if (!framed || taps.length < 3) return;
    busy = true;
    error = "";
    try {
      const blob = await new Promise<Blob>((ok, fail) =>
        framed!.toBlob((b) => (b ? ok(b) : fail(new Error("no picture"))), "image/png"),
      );
      await ownFace.save(blob, profileFromTaps(taps[0], taps[1], taps[2]));
      clear();
    } catch (e) {
      error = `Could not save the face: ${e instanceof Error ? e.message : String(e)}`;
    } finally {
      busy = false;
    }
  }
</script>

<section class="own-face">
  <h3>Jagnar's face</h3>
  <p class="muted">
    {#if ownFace.custom}
      Jagnar shows your own face.
      <button type="button" class="link" onclick={() => void ownFace.reset()}>Back to Jagnar's face</button>
    {:else}
      Use your own face: a photo of you or your pet, turned into a digital bust by Gemini, then animated here like
      Jagnar's.
    {/if}
  </p>

  <ol>
    <li>
      <span>Copy this prompt, open Gemini, attach your photo and send the prompt.</span>
      <blockquote>{FACE_PROMPT}</blockquote>
      <div class="buttons">
        <button type="button" onclick={copy}>{copied ? "Copied" : "Copy"}</button>
        <button type="button" onclick={() => void openUrl("https://gemini.google.com/app")}>Open Gemini</button>
      </div>
    </li>
    <li>
      <span>Download the picture Gemini made and choose it here.</span>
      <div class="buttons">
        <input
          bind:this={input}
          type="file"
          accept="image/png,image/jpeg,image/webp"
          disabled={busy}
          onchange={(e) => void pick(e.currentTarget.files?.[0])}
        />
      </div>
    </li>
  </ol>

  <div class="offline">
    <h4>Or make one from any photo (offline)</h4>
    <p class="muted">
      No Gemini needed: choose a photo, mark the person or animal, and Jagnar turns it into a digit face on this
      computer. Nothing leaves it.
    </p>
    <div class="buttons">
      <input
        bind:this={photoInput}
        type="file"
        accept="image/png,image/jpeg,image/webp"
        disabled={busy}
        aria-label="Choose a photo"
        onchange={(e) => void pickPhoto(e.currentTarget.files?.[0])}
      />
    </div>
    {#if marking}
      <div class="taps">
        <canvas
          bind:this={markCanvas}
          class="mark"
          class:brush={tool !== "move"}
          aria-label="The photo: mark the face and shoulders"
          onpointerdown={markDown}
          onpointermove={markMove}
          onpointerup={markUp}
          onpointercancel={markUp}
        ></canvas>
        <div class="steps">
          <p><strong>Mark the face and shoulders.</strong></p>
          <p class="muted">Drag the oval to move it and size it below; paint with Add or Erase to fix the edge.</p>
          <div class="buttons" role="group" aria-label="Marking tool">
            <button type="button" aria-pressed={tool === "move"} onclick={() => (tool = "move")}>Move oval</button>
            <button type="button" aria-pressed={tool === "add"} onclick={() => (tool = "add")}>Add</button>
            <button type="button" aria-pressed={tool === "erase"} onclick={() => (tool = "erase")}>Erase</button>
          </div>
          <label class="slider">
            Oval width
            <input
              type="range"
              min="0.05"
              max="0.7"
              step="0.01"
              value={photo ? oval.rx / photo.width : 0.3}
              oninput={(e) => setOval("rx", +e.currentTarget.value)}
            />
          </label>
          <label class="slider">
            Oval height
            <input
              type="range"
              min="0.05"
              max="0.7"
              step="0.01"
              value={photo ? oval.ry / photo.height : 0.4}
              oninput={(e) => setOval("ry", +e.currentTarget.value)}
            />
          </label>
          <label class="slider">
            Brush
            <input type="range" min="0.01" max="0.12" step="0.005" bind:value={brush} />
          </label>
          <div class="buttons">
            <button type="button" class="primary" disabled={busy} onclick={() => void makeFace()}>Make the face</button>
            <button
              type="button"
              onclick={() => {
                strokes = [];
                if (photo) oval = defaultOval(photo.width, photo.height);
              }}>Start again</button
            >
            <button type="button" onclick={cancelMark}>Cancel</button>
          </div>
        </div>
      </div>
    {/if}
  </div>

  {#if busy}<p class="muted">Working on the picture…</p>{/if}
  {#if error}<p class="problem">{error}</p>{/if}
  {#each problems as p (p)}<p class="problem">{p}</p>{/each}
  {#each warnings as w (w)}<p class="warning">{w}</p>{/each}

  {#if preview}
    <div class="taps">
      <button type="button" class="pic" aria-label="The face: tap the eyes and the mouth" onclick={tap}>
        <img src={preview} alt="" />
        {#each taps as [x, y], i (i)}
          <span class="dot" style:left="{(x + 0.5) * 100}%" style:top="{(y + 0.5) * 100}%">{i + 1}</span>
        {/each}
      </button>
      <div class="steps">
        <p>
          <strong>{taps.length < 3 ? TAP_WORDS[taps.length] : "All set: the eyes and the mouth are marked."}</strong>
        </p>
        <p class="muted">The eyes will glow and the jaw moves below the mouth when Jagnar talks.</p>
        <div class="buttons">
          <button type="button" disabled={!taps.length} onclick={() => (taps = [])}>Start the taps again</button>
          <button type="button" class="primary" disabled={taps.length < 3 || busy} onclick={save}>Use this face</button>
          <button type="button" onclick={clear}>Cancel</button>
        </div>
      </div>
    </div>
  {/if}
</section>

<style>
  .own-face {
    margin-top: 24px;
    padding-top: 16px;
    border-top: 1px solid var(--qx-border);
  }

  h3 {
    margin: 0 0 6px;
    font-size: 14px;
  }

  .muted {
    color: var(--qx-text-secondary);
  }

  ol {
    display: grid;
    gap: 12px;
    margin: 12px 0;
    padding-left: 18px;
  }

  blockquote {
    margin: 6px 0;
    padding: 8px 10px;
    border-left: 3px solid var(--qx-accent, #3b82f6);
    border-radius: 4px;
    background: var(--qx-bg-raised);
    font-size: 12px;
    user-select: text;
  }

  .buttons {
    display: flex;
    flex-wrap: wrap;
    gap: 8px;
    align-items: center;
    margin-top: 6px;
  }

  .link {
    padding: 0;
    border: 0;
    background: none;
    color: var(--qx-accent, #3b82f6);
    cursor: pointer;
  }

  .problem {
    color: #ef4444;
  }

  .warning {
    color: #d97706;
  }

  .taps {
    display: flex;
    flex-wrap: wrap;
    gap: 16px;
    align-items: flex-start;
    margin-top: 8px;
  }

  .pic {
    position: relative;
    width: 260px;
    height: 260px;
    padding: 0;
    border: 1px solid var(--qx-border);
    border-radius: 8px;
    background: #05080a;
    cursor: crosshair;
    overflow: hidden;
  }

  .pic img {
    display: block;
    width: 100%;
    height: 100%;
    pointer-events: none;
  }

  .dot {
    position: absolute;
    display: grid;
    place-items: center;
    width: 18px;
    height: 18px;
    margin: -9px 0 0 -9px;
    border: 2px solid #fff;
    border-radius: 50%;
    background: #3b82f6;
    color: #fff;
    font-size: 10px;
    font-weight: 700;
    pointer-events: none;
  }

  .steps {
    flex: 1;
    min-width: 200px;
  }

  .offline {
    margin: 4px 0 12px;
  }

  h4 {
    margin: 0 0 4px;
    font-size: 13px;
  }

  .mark {
    width: 260px;
    height: 260px;
    border: 1px solid var(--qx-border);
    border-radius: 8px;
    cursor: move;
    touch-action: none;
  }

  .mark.brush {
    cursor: crosshair;
  }

  .slider {
    display: grid;
    grid-template-columns: 84px 1fr;
    gap: 8px;
    align-items: center;
    max-width: 300px;
    margin-top: 6px;
    font-size: 12px;
  }

  [aria-pressed="true"] {
    border-color: var(--qx-accent, #3b82f6);
    color: var(--qx-accent, #3b82f6);
  }

  .primary {
    background: var(--qx-accent, #3b82f6);
    color: #fff;
  }

  .primary:disabled {
    opacity: 0.45;
    cursor: default;
  }
</style>
