<script lang="ts">
  // g2: a project whose folder is not there any more (deleted, moved or renamed outside Jagnar). Shown in place of
  // the editor, preview, plan and changes, instead of the system's "No such file or directory".
  import FolderX from "@lucide/svelte/icons/folder-x";
  import type { Project } from "$lib/api";
  import { projects } from "$lib/stores/projects.svelte";
  import { removeProjectAsking } from "$lib/projectRemove";

  let { project }: { project: Project } = $props();
  let why = $state("");

  async function findIt() {
    why = await projects.moveWithPicker(project.id);
  }
</script>

<div class="gone">
  <FolderX size={22} />
  <h3>This project's folder is gone</h3>
  <p class="path" title={project.path}>{project.path}</p>
  <p>
    It was deleted, moved or renamed outside Jagnar. If it is somewhere else now, show Jagnar where; its chats, plans
    and settings stay with it.
  </p>
  <div class="actions">
    <button type="button" class="primary" onclick={findIt}>Find its new place…</button>
    <button type="button" onclick={() => removeProjectAsking(project.id, project.name)}>Remove from Jagnar…</button>
  </div>
  {#if why}<p class="why">{why}</p>{/if}
</div>

<style>
  .gone {
    margin: auto;
    max-width: 360px;
    padding: var(--qx-space-3);
    text-align: center;
    color: var(--qx-warning);
  }

  h3 {
    margin: var(--qx-space-2) 0 var(--qx-space-1);
    color: var(--qx-text);
    font-size: 14px;
    font-weight: 600;
  }

  p {
    margin: 0 0 var(--qx-space-2);
    color: var(--qx-text-secondary);
  }

  .path {
    overflow: hidden;
    color: var(--qx-text-muted);
    font-family: var(--qx-font-mono, monospace);
    font-size: 11px;
    text-overflow: ellipsis;
    white-space: nowrap;
  }

  .actions {
    display: flex;
    justify-content: center;
    gap: var(--qx-space-2);
  }

  button {
    padding: 6px 12px;
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: transparent;
    color: var(--qx-text);
    font: inherit;
    cursor: pointer;
  }

  button.primary {
    border-color: transparent;
    background: var(--qx-accent);
    color: #fff;
  }

  .why {
    margin-top: var(--qx-space-2);
    color: var(--qx-danger);
  }
</style>
