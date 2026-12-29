<script lang="ts">
  import { shownError } from "$lib/stores/linkState.svelte";
  import { contextMenu, copyText } from "$lib/stores/contextMenu.svelte";
  import * as files from "$lib/fileActions";
  import Ellipsis from "@lucide/svelte/icons/ellipsis";
  import ProjectPanel from "./ProjectPanel.svelte";
  import MachineSwitcher from "./MachineSwitcher.svelte";
  import AssistantOrb from "./AssistantOrb.svelte";
  import { panel, type PanelView } from "$lib/stores/panel.svelte";
  import LayoutGrid from "@lucide/svelte/icons/layout-grid";
  import Files from "@lucide/svelte/icons/files";
  import Search from "@lucide/svelte/icons/search";
  import GitBranch from "@lucide/svelte/icons/git-branch";
  import Bug from "@lucide/svelte/icons/bug";
  import InboxView from "./InboxView.svelte";
  import { inbox } from "$lib/stores/inbox.svelte";
  import House from "@lucide/svelte/icons/house";
  import Inbox from "@lucide/svelte/icons/inbox";
  import FolderKanban from "@lucide/svelte/icons/folder-kanban";
  import ListChecks from "@lucide/svelte/icons/list-checks";
  import Bot from "@lucide/svelte/icons/bot";
  import Server from "@lucide/svelte/icons/server";
  import Brain from "@lucide/svelte/icons/brain";
  import { memory } from "$lib/stores/memory.svelte";
  import ListTodo from "@lucide/svelte/icons/list-todo";
  import BellRing from "@lucide/svelte/icons/bell-ring";
  import { tasks } from "$lib/stores/tasks.svelte";
  import { isOpenReminder } from "$lib/stores/inbox.svelte";
  import AppWindow from "@lucide/svelte/icons/app-window";
  import { windows } from "$lib/stores/windows.svelte";
  import { masters } from "$lib/stores/masters.svelte";
  import { switcher } from "$lib/stores/switcher.svelte";
  import Plus from "@lucide/svelte/icons/plus";
  import PanelLeft from "@lucide/svelte/icons/panel-left";
  import Settings2 from "@lucide/svelte/icons/settings-2";
  import X from "@lucide/svelte/icons/x";
  import Star from "@lucide/svelte/icons/star";
  import { chatGroups } from "$lib/agent/handover";
  import type { Session } from "$lib/api";
  import { removeProjectAsking } from "$lib/projectRemove";
  import FolderX from "@lucide/svelte/icons/folder-x";
  import { layout } from "$lib/layout/layout.svelte";
  import { projects, kindStyle } from "$lib/stores/projects.svelte";
  import { judgeTabs } from "$lib/stores/judgeTabs.svelte";
  import { agent } from "$lib/stores/agent.svelte";
  import { ui } from "$lib/stores/ui.svelte";
  import { settings } from "$lib/stores/settings.svelte";

  /** The sidebar's modes (15h): the workspace, or the current project's files, search, git and debugging. */
  const MODES = [
    { id: "workspace", label: "Workspace: projects, sessions, Inbox", icon: LayoutGrid },
    { id: "explorer", label: "Explorer: the project's files", icon: Files },
    { id: "search", label: "Search in the project", icon: Search },
    { id: "git", label: "Git: changes, commits, branches", icon: GitBranch },
    { id: "debug", label: "Run and debug", icon: Bug },
  ] as const;

  function pickMode(id: PanelView) {
    if (collapsed && id !== "workspace") layout.toggleSidebarCollapsed();
    panel.show(id);
  }

  /** A chat picked here is shown in the chat tab (an open judge tab stays, its judge goes on). */
  function showChatTab() {
    if (projects.current) judgeTabs.chat(projects.current.id);
  }

  function openChat(id: string) {
    showChatTab();
    void agent.select(id);
  }

  /** Where the Inbox drop-down opens: beside the Inbox entry. */
  let inboxAt = $state({ left: 260, top: 120 });

  /** Opened from elsewhere (the Reminders page's "Open in the Inbox"): it opens beside the Inbox entry too. */
  $effect(() => {
    if (!ui.inboxOpen) return;
    const r = document.querySelector<HTMLElement>('[data-nav="inbox"]')?.getBoundingClientRect();
    if (r) inboxAt = { left: r.right + 8, top: r.top };
  });

  const items = [
    { id: "home", label: "Home", icon: House },
    { id: "inbox", label: "Inbox", icon: Inbox },
    { id: "projects", label: "Projects", icon: FolderKanban },
    { id: "plans", label: "Plans", icon: ListChecks },
    { id: "tasks", label: "Tasks", icon: ListTodo },
    { id: "reminders", label: "Reminders", icon: BellRing },
    { id: "agents", label: "Agents", icon: Bot },
    { id: "memory", label: "Memory", icon: Brain },
    { id: "servers", label: "Servers", icon: Server },
  ];

  let collapsed = $derived(layout.state.sidebarCollapsed);
  let waiting = $derived(agent.sessions.filter((s) => s.status === "waiting").length + inbox.unread);
  /** T2: reminders that came and wait for Done or Snooze on the shown machine; T1: its tasks whose last run failed. */
  let dueReminders = $derived(
    inbox.items.filter((i) => isOpenReminder(i) && (i.master ?? null) === settings.machine && !i.offline).length,
  );

  /** The session list (24s part 2): starred chats under Saved on top; a filter box once the list is long. */
  let chatFilter = $state("");
  let groups = $derived(chatGroups(agent.chats, chatFilter));
  let showFilter = $derived(agent.chats.length > 6 || chatFilter !== "");

  // The shown machine cannot be reached (24z3 Part E): its projects and chats are read-only, the Inbox stays.
  let held = $derived(switcher.held !== null);

  /** The lit entry follows what is shown (s7, s11), not the last click: a chat or Changes shown means Home. */
  let lit = $derived(
    ui.inboxOpen
      ? "inbox"
      : ui.settings === "agents" || ui.settings === "memory" || ui.settings === "servers"
        ? ui.settings
        : ui.settings
          ? null
          : ui.view === "plan"
            ? "plans"
            : ui.view === "organiser" && ui.organiserTab !== "today"
              ? ui.organiserTab
              : "home",
  );

  function navigate(id: string) {
    ui.section = id;
    if (id === "home") {
      ui.closeSettings();
      if (ui.view === "plan" || ui.view === "organiser") ui.show("editor");
    }
    if (id === "plans") ui.show("plan");
    if (id === "agents" || id === "memory" || id === "servers") ui.openSettings(id);
    if (id === "tasks" || id === "reminders") {
      ui.closeSettings();
      ui.openOrganiser(id);
    }
    if (id === "inbox") {
      const el = document.querySelector<HTMLElement>('[data-nav="inbox"]');
      const r = el?.getBoundingClientRect();
      if (r) inboxAt = { left: r.right + 8, top: r.top };
      ui.inboxOpen = !ui.inboxOpen;
    }
    if (id === "projects") projects.addWithPicker();
  }

  const removeProject = removeProjectAsking;

  /** g2: a project whose folder is gone points at its new place; a refusal shows above the list. */
  async function moveProject(id: string) {
    const why = await projects.moveWithPicker(id);
    if (why) projects.error = why;
  }

  const dot = (status: string) =>
    status === "running"
      ? "running"
      : status === "waiting"
        ? "waiting"
        : status === "failed"
          ? "failed"
          : status === "idle"
            ? "done"
            : "muted";
</script>

<svelte:window
  onkeydown={(e) => e.key === "Escape" && ui.inboxOpen && (ui.inboxOpen = false)}
  onpointerdown={(e) => {
    if (!ui.inboxOpen) return;
    const t = e.target as HTMLElement;
    if (!t.closest(".inbox-pop") && !t.closest('[data-nav="inbox"]')) ui.inboxOpen = false;
  }}
/>

{#if ui.inboxOpen}
  <div class="inbox-pop" style:left="{inboxAt.left}px" style:top="{inboxAt.top}px" role="dialog" aria-label="Inbox">
    <InboxView />
  </div>
{/if}

<nav class="sidebar" class:collapsed aria-label="Main">
  <AssistantOrb {collapsed} />
  <MachineSwitcher {collapsed} onmanage={() => navigate("servers")} />

  <div class="modes" class:vertical={collapsed} role="tablist" aria-label="Sidebar">
    {#each MODES as m (m.id)}
      <button
        type="button"
        role="tab"
        aria-selected={panel.view === m.id}
        class:on={panel.view === m.id}
        title={m.label}
        aria-label={m.label}
        onclick={() => pickMode(m.id)}><m.icon size={15} /></button
      >
    {/each}
    {#if panel.view === "explorer" && !collapsed}
      <button
        type="button"
        class="sections-button"
        class:on={panel.menuOpen}
        title="Show or hide sections"
        aria-label="Sections"
        onclick={() => (panel.menuOpen = !panel.menuOpen)}><Ellipsis size={15} /></button
      >
    {/if}
  </div>

  {#if panel.view !== "workspace" && !collapsed}
    <div class="project-panel" class:held inert={held}>
      {#if projects.current}
        <ProjectPanel project={projects.current} views={false} />
      {:else}
        <p class="empty">Add a project to see its files.</p>
      {/if}
    </div>
  {:else}
    <ul class="items">
      {#each items as item (item.id)}
        <li>
          <button
            type="button"
            class="item"
            class:current={lit === item.id}
            data-nav={item.id}
            aria-current={lit === item.id ? "page" : undefined}
            title={collapsed ? item.label : undefined}
            onclick={() => navigate(item.id)}
          >
            <item.icon size={16} />
            {#if !collapsed}<span>{item.label}</span>{/if}
            {#if item.id === "memory" && memory.waiting > 0}<span
                class="pill"
                title="{memory.waiting} suggested by agents">{memory.waiting}</span
              >{/if}
            {#if item.id === "reminders" && dueReminders > 0}<span
                class="pill reminder"
                title="{dueReminders} due: Done or Snooze in the Inbox">{dueReminders}</span
              >{/if}
            {#if item.id === "tasks" && tasks.failing > 0}<span
                class="pill failed"
                title="{tasks.failing} whose last run failed">{tasks.failing}</span
              >{/if}
            {#if item.id === "inbox" && waiting > 0}<span class="pill" title="{waiting} waiting for you or not read yet"
                >{waiting}</span
              >{/if}
          </button>
        </li>
      {/each}
    </ul>

    {#if !collapsed}
      <section class="group projects-group" class:held inert={held}>
        <header>
          <span>Projects</span>
          <button
            type="button"
            class="add"
            title="Add a project"
            aria-label="Add a project"
            onclick={() => projects.addWithPicker()}
          >
            <Plus size={14} />
          </button>
        </header>
        {#if shownError(projects.error)}<p class="error">{shownError(projects.error)}</p>{/if}
        {#each projects.list as p (p.id)}
          {@const style = kindStyle(p.kind)}
          <div class="project" class:current={p.id === projects.currentId}>
            <button
              type="button"
              class="project-main"
              oncontextmenu={(e) =>
                contextMenu.show(e, [
                  [
                    { label: "Open", action: () => projects.select(p.id) },
                    { label: "Open in a new window", action: () => windows.openProject(p.id, p.name) },
                  ],
                  [{ label: "Project settings…", action: () => (ui.settingsFor = p.id) }],
                  !p.master && [
                    { label: "Copy path", action: () => copyText(p.path) },
                    { label: "Reveal in File Explorer", action: () => files.reveal(p, "") },
                  ],
                  p.missing && [{ label: "Find its new place…", action: () => moveProject(p.id) }],
                  [{ label: "Remove from Jagnar…", danger: true, action: () => removeProject(p.id, p.name) }],
                ])}
              title="{p.missing ? 'Folder gone: ' : ''}{p.master
                ? `On ${(p.master && masters.find(p.master)?.name) ?? 'a server'}: `
                : ''}{p.path}  ·  {style.label}"
              onclick={() => {
                // A project open in another window: bring that window forward instead of editing it twice.
                const other = windows.windowOf(p.id);
                if (other) windows.focus(other);
                else projects.select(p.id);
              }}
            >
              <span class="kind" style:background={style.color}>{style.label.slice(0, 1)}</span>
              <span class="project-name"
                >{p.name}{#if projects.hint(p)}<span class="project-hint">{` · ${projects.hint(p)}`}</span>{/if}</span
              >
              {#if p.missing}<span class="gone" title="Its folder is gone"><FolderX size={11} /></span>{/if}
              {#if p.master}<span class="remote" title="On a server"><Server size={11} /></span>{/if}
              {#if windows.windowOf(p.id)}<span class="elsewhere" title="Open in another window (click to go there)"
                  ><AppWindow size={11} /></span
                >{/if}
            </button>
            <button
              type="button"
              class="mini"
              title="Open in a new window"
              aria-label="Open {p.name} in a new window"
              onclick={() => windows.openProject(p.id, p.name)}
            >
              <AppWindow size={13} />
            </button>
            <button
              type="button"
              class="mini"
              title="Project settings"
              aria-label="Settings for {p.name}"
              onclick={() => (ui.settingsFor = p.id)}
            >
              <Settings2 size={13} />
            </button>
            <button
              type="button"
              class="mini"
              title="Remove from Jagnar"
              aria-label="Remove {p.name}"
              onclick={() => removeProject(p.id, p.name)}
            >
              <X size={13} />
            </button>
          </div>
        {:else}
          <!-- A machine that cannot be reached (24z3 Part E): its projects are not known, not missing. -->
          <p class="empty">{held ? "Not connected." : "No projects yet. Use + to add a folder."}</p>
        {/each}
      </section>

      {#if settings.value.ai}
        <section class="group sessions" class:held inert={held}>
          <header>
            <span>Sessions</span>
            {#if projects.current}
              <button
                type="button"
                class="add"
                title="New session"
                aria-label="New session"
                onclick={() => {
                  showChatTab();
                  agent.newSession();
                }}
              >
                <Plus size={14} />
              </button>
            {/if}
          </header>
          {#snippet chatRow(s: Session)}
            <div class="session" class:current={s.id === agent.selectedId}>
              <button
                type="button"
                class="session-main"
                oncontextmenu={(e) =>
                  contextMenu.show(e, [
                    [{ label: "Open", action: () => openChat(s.id) }],
                    [
                      {
                        label: s.saved ? "Unstar" : "Star (keep under Saved)",
                        action: () => agent.star(s.id, !s.saved),
                      },
                      {
                        label: "Rename…",
                        action: () =>
                          contextMenu.ask("Rename the session", s.title, "Rename", (t) => agent.rename(s.id, t)),
                      },
                      ...(s.saved ? [] : [{ label: "Delete", danger: true, action: () => agent.remove(s.id) }]),
                    ],
                  ])}
                title="{s.title} · {s.model}"
                onclick={() => openChat(s.id)}
              >
                <span class="session-title">{s.title}</span>
                <span class="dot {dot(s.status)}" title={s.status}></span>
              </button>
              <button
                type="button"
                class="mini star"
                class:on={s.saved}
                title={s.saved ? "Unstar" : "Star: keep under Saved"}
                aria-label={s.saved ? "Unstar the chat" : "Star the chat"}
                aria-pressed={!!s.saved}
                onclick={() => agent.star(s.id, !s.saved)}
              >
                <Star size={12} fill={s.saved ? "currentColor" : "none"} />
              </button>
              {#if !s.saved}
                <button
                  type="button"
                  class="mini"
                  title="Delete session"
                  aria-label="Delete session"
                  onclick={() => agent.remove(s.id)}
                >
                  <X size={12} />
                </button>
              {/if}
            </div>
          {/snippet}
          {#if showFilter}
            <input
              class="chat-filter"
              type="search"
              placeholder="Find a chat"
              aria-label="Find a chat by its title"
              bind:value={chatFilter}
              onkeydown={(e) => e.key === "Escape" && (chatFilter = "")}
            />
          {/if}
          {#if groups.saved.length}
            <div class="subhead">Saved</div>
            {#each groups.saved as s (s.id)}{@render chatRow(s)}{/each}
            {#if groups.rest.length}<div class="subhead">Recent</div>{/if}
          {/if}
          {#each groups.rest as s (s.id)}
            {@render chatRow(s)}
          {:else}
            {#if !groups.saved.length && !held}
              <p class="empty">
                {chatFilter
                  ? "No chat title matches."
                  : projects.current
                    ? "Agent sessions appear here."
                    : "Add a project to start."}
              </p>
            {/if}
          {/each}
        </section>
      {:else}
        <div class="sessions"></div>
      {/if}
    {/if}
  {/if}

  <div class="bottom">
    <button
      type="button"
      class="item"
      class:current={!!ui.settings}
      title={collapsed ? "Settings" : undefined}
      onclick={() => (ui.settings ? ui.closeSettings() : ui.openSettings())}
    >
      <Settings2 size={16} />
      {#if !collapsed}<span>Settings</span>{/if}
    </button>
    <!-- Open: one line with Settings, the collapse button only an icon at its end. -->
    <button
      type="button"
      class="item fold"
      title={collapsed ? "Expand sidebar" : "Collapse sidebar"}
      aria-label={collapsed ? "Expand sidebar" : "Collapse sidebar"}
      onclick={() => layout.toggleSidebarCollapsed()}
    >
      <PanelLeft size={16} />
    </button>
  </div>
</nav>

<style>
  .held {
    opacity: 0.45;
  }

  .sidebar {
    height: 100%;
    display: flex;
    flex-direction: column;
    padding: var(--qx-space-2) var(--qx-space-2) var(--qx-space-2) var(--qx-space-3);
    overflow: hidden;
  }

  .sidebar.collapsed {
    padding: var(--qx-space-2);
    align-items: center;
  }

  button {
    font: inherit;
  }

  .items {
    margin: 0 0 var(--qx-space-4);
    padding: 0;
    list-style: none;
  }

  .item {
    width: 100%;
    display: flex;
    align-items: center;
    gap: 10px;
    padding: 6px var(--qx-space-2);
    border: 0;
    border-radius: var(--qx-radius-button);
    background: transparent;
    color: var(--qx-text-secondary);
    text-align: left;
    cursor: pointer;
  }

  .collapsed .item {
    width: 34px;
    height: 34px;
    justify-content: center;
    padding: 0;
  }

  .item:hover,
  .item.current {
    background: var(--qx-bg-raised);
    color: var(--qx-text);
  }

  .pill {
    margin-left: auto;
    min-width: 18px;
    padding: 0 5px;
    border-radius: 9px;
    background: var(--qx-status-waiting);
    color: #1c1c1f;
    font-size: 11px;
    font-weight: 700;
    text-align: center;
  }

  .pill.failed {
    background: var(--qx-status-failed);
    color: #fff;
  }

  .group {
    margin-bottom: var(--qx-space-4);
    min-height: 0;
  }

  /* Projects and sessions share the height left under the menu: two thirds to projects and one third to sessions
     when both are long, and a short list gives what it does not need to the other. Each scrolls inside its own part;
     Settings stays at the bottom. */
  .sessions,
  .projects-group {
    flex: 1 1 0;
    max-height: max-content;
    overflow-y: auto;
  }

  .projects-group {
    flex-grow: 2;
  }

  .group header {
    display: flex;
    align-items: center;
    justify-content: space-between;
    padding: 0 var(--qx-space-2) var(--qx-space-1);
    color: var(--qx-text-muted);
    font-size: var(--qx-text-section);
    text-transform: uppercase;
    letter-spacing: 0.08em;
  }

  .add {
    width: 22px;
    height: 22px;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--qx-text-muted);
    cursor: pointer;
  }

  .add:hover {
    background: var(--qx-bg-raised);
    color: var(--qx-text);
  }

  .project,
  .session {
    display: flex;
    align-items: center;
    border-radius: var(--qx-radius-button);
  }

  .project:hover,
  .project.current,
  .session:hover,
  .session.current {
    background: var(--qx-bg-raised);
  }

  .project-main,
  .session-main {
    flex: 1;
    min-width: 0;
    display: flex;
    align-items: center;
    gap: var(--qx-space-2);
    padding: 5px var(--qx-space-2);
    border: 0;
    background: transparent;
    color: var(--qx-text-secondary);
    text-align: left;
    cursor: pointer;
  }

  .project.current .project-main,
  .session.current .session-main {
    color: var(--qx-text);
  }

  .kind {
    flex: none;
    width: 18px;
    height: 18px;
    display: grid;
    place-items: center;
    border-radius: 5px;
    color: #141416;
    font-size: 10px;
    font-weight: 800;
  }

  .project-name,
  .session-title {
    flex: 1;
    overflow: hidden;
    white-space: nowrap;
    text-overflow: ellipsis;
  }

  /* Same-named projects: the folder that tells them apart. */
  .project-hint {
    color: var(--qx-text-muted);
  }

  .mini {
    flex: none;
    width: 22px;
    height: 22px;
    display: grid;
    place-items: center;
    border: 0;
    border-radius: 6px;
    background: transparent;
    color: var(--qx-text-muted);
    cursor: pointer;
    visibility: hidden;
  }

  .project:hover .mini,
  .session:hover .mini {
    visibility: visible;
  }

  .mini:hover {
    color: var(--qx-text);
  }

  .mini.star.on {
    visibility: visible;
    color: var(--qx-status-waiting);
  }

  .chat-filter {
    width: 100%;
    box-sizing: border-box;
    margin: 0 0 var(--qx-space-1);
    padding: 4px var(--qx-space-2);
    border: 1px solid var(--qx-border);
    border-radius: var(--qx-radius-button);
    background: var(--qx-bg-window);
    color: var(--qx-text);
    font: inherit;
    font-size: var(--qx-text-small);
  }

  .chat-filter:focus {
    outline: none;
    border-color: var(--qx-accent);
  }

  .subhead {
    padding: var(--qx-space-1) var(--qx-space-2) 2px;
    color: var(--qx-text-muted);
    font-size: 10px;
    text-transform: uppercase;
    letter-spacing: 0.08em;
  }

  .dot {
    flex: none;
    width: 7px;
    height: 7px;
    border-radius: 50%;
    background: var(--qx-text-muted);
  }

  .dot.running {
    background: var(--qx-status-running);
  }

  .dot.waiting {
    background: var(--qx-status-waiting);
  }

  .dot.done {
    background: var(--qx-status-done);
  }

  .dot.failed {
    background: var(--qx-status-failed);
  }

  .dot.muted {
    background: var(--qx-border);
  }

  .empty,
  .error {
    margin: 0;
    padding: 4px var(--qx-space-2);
    color: var(--qx-text-muted);
    font-size: var(--qx-text-small);
  }

  .error {
    color: var(--qx-status-failed);
  }

  .inbox-pop {
    position: fixed;
    z-index: 50;
    overflow-y: auto;
    width: 420px;
    max-height: min(560px, calc(100vh - 140px));
    border: 1px solid var(--qx-border);
    border-radius: 10px;
    background: var(--qx-bg-panel);
    box-shadow: 0 10px 30px rgb(0 0 0 / 45%);
  }

  .modes {
    display: flex;
    gap: 2px;
    margin: 4px 0 6px;
    padding: 2px;
    border-radius: 7px;
    background: var(--qx-bg-raised);
  }

  .modes.vertical {
    flex-direction: column;
    background: transparent;
  }

  .modes button {
    flex: 1;
    display: grid;
    place-items: center;
    height: 26px;
    min-width: 28px;
    border: none;
    border-radius: 5px;
    background: transparent;
    color: var(--qx-text-muted);
    cursor: pointer;
  }

  .modes button:hover {
    color: var(--qx-text);
  }

  .modes .sections-button {
    flex: none;
    width: 28px;
  }

  .modes button.on {
    background: var(--qx-bg-panel);
    color: var(--qx-text);
    box-shadow: 0 0 0 1px var(--qx-border);
  }

  .project-panel {
    flex: 1;
    min-height: 0;
    margin: 0 -4px;
  }

  .bottom {
    margin-top: auto;
    padding-top: var(--qx-space-2);
    width: 100%;
  }

  .sidebar:not(.collapsed) .bottom {
    display: flex;
    align-items: center;
    gap: 2px;
  }

  .sidebar:not(.collapsed) .bottom .fold {
    width: auto;
    flex: none;
  }

  .collapsed .bottom {
    display: flex;
    justify-content: center;
  }

  .gone {
    display: inline-flex;
    margin-left: 4px;
    color: var(--qx-warning);
  }

  .remote {
    display: inline-flex;
    margin-left: 4px;
    color: var(--qx-text-muted);
  }

  .elsewhere {
    flex: none;
    display: inline-flex;
    margin-left: 4px;
    color: var(--qx-accent);
  }
</style>
