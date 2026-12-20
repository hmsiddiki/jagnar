<script lang="ts">
  /**
   * PLAN-ASSISTANT 8: "Use your own face". A ready prompt for Gemini (copy it, open Gemini), then the picture Gemini
   * made: the black background is cut away and the bust framed (no model), the preview says why a picture does not
   * fit, the user taps the two eyes and the mouth once, and the face is used everywhere Jagnar shows (sidebar, layer,
   * own window, floating face). "Back to Jagnar's face" undoes it.
   */
  import { openUrl } from "@tauri-apps/plugin-opener";
  import { cutOut } from "$lib/assistant/faceCutout";
  import { FACE_PROMPT, profileFromTaps, type Point } from "$lib/assistant/faceProfile";
  import { ownFace } from "$lib/assistant/ownFace.svelte";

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

  /** Reads the chosen picture, cuts the background away and frames it. */
  async function pick(file: File | undefined): Promise<void> {
    clear();
    if (!file) return;
    busy = true;
    try {
      const bmp = await createImageBitmap(file);
      const k = Math.min(1, READ_MAX / Math.max(bmp.width, bmp.height));
      const w = Math.max(1, Math.round(bmp.width * k)),
        h = Math.max(1, Math.round(bmp.height * k));
      const src = document.createElement("canvas");
      src.width = w;
      src.height = h;
      const g = src.getContext("2d", { willReadFrequently: true })!;
      g.drawImage(bmp, 0, 0, w, h);
      bmp.close();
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
    } catch (e) {
      error = `Could not read the picture: ${e instanceof Error ? e.message : String(e)}`;
    } finally {
      busy = false;
      if (input) input.value = "";
    }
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

  .primary {
    background: var(--qx-accent, #3b82f6);
    color: #fff;
  }

  .primary:disabled {
    opacity: 0.45;
    cursor: default;
  }
</style>
