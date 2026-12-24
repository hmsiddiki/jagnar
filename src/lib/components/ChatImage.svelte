<script lang="ts" module>
  /**
   * Stored images already read, by file name (a conversation shown again does not read them again); the last ones
   * only, so a long chat of screenshots does not keep them all in memory.
   */
  const loaded = new Map<string, Promise<string>>();
  const KEPT = 40;
</script>

<script lang="ts">
  /**
   * An image in the conversation or in the message box: a thumbnail; a click shows it whole over the window (Esc or a
   * click closes it). A stored image (sent earlier) is read from the data folder.
   */
  import { routed as invoke } from "$lib/remote";
  import type { ShownImage } from "$lib/agent/events";
  import { OVER_FACE_Z, toBody } from "$lib/overFace";

  let { image, size = 160 }: { image: ShownImage; size?: number } = $props();

  let src = $state("");
  let missing = $state(false);
  let open = $state(false);
  /** A stored image is read when its place comes into view (PLAN-LIVE-VIEW step 2), not when the chat opens. */
  let spot = $state<HTMLElement>();
  let seen = $state(typeof IntersectionObserver === "undefined");

  $effect(() => {
    if (!spot || seen) return;
    const watch = new IntersectionObserver((entries) => {
      if (entries.some((e) => e.isIntersecting)) seen = true;
    });
    watch.observe(spot);
    return () => watch.disconnect();
  });

  $effect(() => {
    const { src: inHand, file } = image;
    if (inHand) {
      src = inHand;
      return;
    }
    if (!file || !seen) return;
    let p = loaded.get(file);
    if (p) loaded.delete(file);
    else {
      p = invoke<string>("attachment_image", { file });
      p.catch(() => loaded.delete(file));
    }
    loaded.set(file, p);
    while (loaded.size > KEPT) loaded.delete(loaded.keys().next().value as string);
    p.then((s) => (src = s)).catch(() => (missing = true));
  });

  function keydown(e: KeyboardEvent) {
    if (open && e.key === "Escape") {
      e.stopPropagation();
      open = false;
    }
  }
</script>

<svelte:window onkeydown={keydown} />

{#if src}
  <button
    type="button"
    class="thumb"
    style:max-width="{size}px"
    style:max-height="{size}px"
    title="{image.name} (click to view)"
    aria-label="View {image.name}"
    onclick={() => (open = true)}
  >
    <img {src} alt={image.name} style:max-width="{size}px" style:max-height="{size}px" />
  </button>
{:else if missing}
  <span class="gone" title="This image is no longer stored">🖼 {image.name}</span>
{:else if image.file}
  <span class="spot" bind:this={spot} style:width="{Math.min(size, 120)}px" style:height="{Math.min(size, 80)}px"
  ></span>
{/if}

{#if open}
  <!-- On <body>, above the assistant's face in every face mode (owner's bug, PLAN-LIVE-MODE step 9). -->
  <div class="viewer" role="presentation" use:toBody style:z-index={OVER_FACE_Z} onclick={() => (open = false)}>
    <img {src} alt={image.name} />
    <span class="caption">{image.name}</span>
  </div>
{/if}

<style>
  .spot {
    display: inline-block;
    border-radius: 4px;
    background: rgb(128 128 128 / 12%);
  }

  .thumb {
    display: inline-block;
    padding: 0;
    overflow: hidden;
    border: 1px solid var(--qx-border);
    border-radius: 6px;
    background: var(--qx-bg-window);
    line-height: 0;
    cursor: zoom-in;
  }

  .thumb img {
    display: block;
    object-fit: contain;
  }

  .gone {
    color: var(--qx-text-secondary);
    font-size: 11.5px;
  }

  .viewer {
    position: fixed;
    inset: 0;
    display: flex;
    flex-direction: column;
    gap: 8px;
    align-items: center;
    justify-content: center;
    padding: 32px;
    background: rgb(0 0 0 / 80%);
    cursor: zoom-out;
  }

  .viewer img {
    max-width: 100%;
    max-height: calc(100% - 28px);
    object-fit: contain;
    border-radius: 4px;
    box-shadow: 0 8px 32px rgb(0 0 0 / 50%);
  }

  .caption {
    color: #ddd;
    font-size: 12px;
  }
</style>
