<script lang="ts">
  /**
   * A picture opened in the editor (owner 2026-12-22: a picture made by the voice, or one opened from the files, shows
   * in the work area instead of an outside viewer, so the face can step aside for it). Read whole (up to 5 MB).
   */
  import { api, errorText, type Project } from "$lib/api";
  import { absolutePath } from "$lib/fileActions";

  let { project, path }: { project: Project; path: string } = $props();

  let src = $state("");
  let error = $state("");

  $effect(() => {
    const file = absolutePath(project, path);
    let gone = false;
    src = "";
    error = "";
    api.attachments
      .file(file)
      .then((a) => {
        if (gone) return;
        if (a.kind === "image") src = `data:${a.mediaType};base64,${a.data}`;
        else error = "This file is not a picture that can be shown.";
      })
      .catch((e) => !gone && (error = errorText(e)));
    return () => (gone = true);
  });
</script>

<div class="image-view">
  {#if src}
    <img {src} alt={path} />
  {:else if error}
    <p class="err">{error}</p>
  {:else}
    <p>Loading the picture…</p>
  {/if}
</div>

<style>
  .image-view {
    flex: 1;
    min-height: 0;
    display: grid;
    place-items: center;
    padding: 16px;
    overflow: auto;
    background: repeating-conic-gradient(rgba(127, 127, 127, 0.08) 0 25%, transparent 0 50%) 0 0 / 16px 16px;
  }

  img {
    max-width: 100%;
    max-height: 100%;
    object-fit: contain;
  }

  p {
    color: var(--qx-text-dim, #8a8a8a);
  }

  .err {
    color: #f87171;
  }
</style>
