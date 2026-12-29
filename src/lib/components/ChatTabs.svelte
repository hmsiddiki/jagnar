<script lang="ts">
  /**
   * The chat pane's tab strip (PLAN-JUDGE-CHAT step 6): the chat shown (as before) and the project's pinned judge
   * tabs. Shown only while the project has a judge tab open. Switching or closing a tab stops nothing.
   */
  import MessageSquare from "@lucide/svelte/icons/message-square";
  import Gavel from "@lucide/svelte/icons/gavel";
  import X from "@lucide/svelte/icons/x";
  import { agent } from "$lib/stores/agent.svelte";
  import { judgeTabs } from "$lib/stores/judgeTabs.svelte";

  let { projectId }: { projectId: string } = $props();

  const tabs = $derived(judgeTabs.of(projectId));
  const chatTitle = $derived(agent.selected?.title?.trim() || "New chat");
</script>

{#if tabs.tabs.length}
  <div class="chat-tabs" role="tablist" aria-label="Chats">
    <div class="tab" class:active={tabs.active === null}>
      <button
        type="button"
        role="tab"
        aria-selected={tabs.active === null}
        title={chatTitle}
        onclick={() => judgeTabs.chat(projectId)}
      >
        <MessageSquare size={12} />
        <span class="name">{chatTitle}</span>
      </button>
    </div>
    {#each tabs.tabs as tab (tab.planId)}
      <div class="tab" class:active={tabs.active === tab.planId}>
        <button
          type="button"
          role="tab"
          aria-selected={tabs.active === tab.planId}
          title={tab.title}
          onclick={() => judgeTabs.focus(projectId, tab.planId)}
          onauxclick={(e) => e.button === 1 && judgeTabs.close(projectId, tab.planId)}
        >
          <Gavel size={12} />
          <span class="name">{tab.title}</span>
        </button>
        <button
          type="button"
          class="close"
          aria-label="Close {tab.title}"
          title="Close the tab (the judge and the run go on)"
          onclick={() => judgeTabs.close(projectId, tab.planId)}
        >
          <X size={11} />
        </button>
      </div>
    {/each}
  </div>
{/if}

<style>
  .chat-tabs {
    flex: none;
    display: flex;
    gap: 2px;
    overflow-x: auto;
    scrollbar-width: none;
    padding: 0 0 var(--qx-space-1);
  }

  .tab {
    display: flex;
    align-items: center;
    min-width: 0;
    max-width: 220px;
    border-radius: var(--qx-radius-button);
    color: var(--qx-text-secondary);
  }

  .tab.active {
    background: var(--qx-bg-raised);
    color: var(--qx-text);
  }

  .tab:hover:not(.active) {
    background: color-mix(in srgb, var(--qx-bg-raised) 60%, transparent);
  }

  .tab button {
    display: flex;
    align-items: center;
    gap: var(--qx-space-1);
    min-width: 0;
    padding: 3px var(--qx-space-2);
    border: 0;
    background: transparent;
    color: inherit;
    font: inherit;
    font-size: var(--qx-text-small);
    cursor: pointer;
  }

  .tab button.close {
    padding: 3px 4px;
    color: var(--qx-text-muted);
  }

  .tab button.close:hover {
    color: var(--qx-text);
  }

  .name {
    overflow: hidden;
    text-overflow: ellipsis;
    white-space: nowrap;
  }
</style>
