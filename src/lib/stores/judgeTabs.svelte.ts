/**
 * The chat pane's judge tabs (PLAN-JUDGE-CHAT step 6), per project, kept across restarts. A judge tab only shows
 * and talks to a plan's judge: opening, switching or closing one never stops the judge or a run.
 *
 * `heard` is called from the run watch (a `judge` event after a turn, or the run's own `view` events while it goes
 * on): an open judge tab reads its new lines when its tick moves.
 */
import {
  JUDGE_TABS_KEY,
  closeTab,
  focusTab,
  openTab,
  parseTabs,
  showChat,
  tabsOf,
  type AllTabs,
  type ProjectTabs,
} from "$lib/agent/judgeTabs";

function load(): AllTabs {
  try {
    return parseTabs(typeof localStorage !== "undefined" ? localStorage.getItem(JUDGE_TABS_KEY) : null);
  } catch {
    return {};
  }
}

class JudgeTabsStore {
  all = $state<AllTabs>(load());
  /** Moves when a project's judge lines may have changed (by project id). */
  ticks = $state<Record<string, number>>({});

  of(projectId: string | null | undefined): ProjectTabs {
    return projectId ? tabsOf(this.all, projectId) : { tabs: [], active: null };
  }

  /** The judge tab shown for the project, or null (the chat is shown). */
  shown(projectId: string | null | undefined): number | null {
    return this.of(projectId).active;
  }

  open(projectId: string, planId: number, title: string): void {
    this.#set(openTab(this.all, projectId, planId, title));
  }

  focus(projectId: string, planId: number): void {
    this.#set(focusTab(this.all, projectId, planId));
  }

  chat(projectId: string): void {
    this.#set(showChat(this.all, projectId));
  }

  close(projectId: string, planId: number): void {
    this.#set(closeTab(this.all, projectId, planId));
  }

  /** Judge lines may have changed in the project: its open judge tab reads what is new. */
  heard(projectId: string): void {
    if (!this.of(projectId).tabs.length) return;
    this.ticks = { ...this.ticks, [projectId]: (this.ticks[projectId] ?? 0) + 1 };
  }

  /** Read the kept tabs again (a reload in tests). */
  reload(): void {
    this.all = load();
  }

  #set(next: AllTabs): void {
    if (next === this.all) return;
    this.all = next;
    try {
      if (typeof localStorage !== "undefined") localStorage.setItem(JUDGE_TABS_KEY, JSON.stringify(next));
    } catch {
      // Full or blocked storage: the tabs stay for this window only.
    }
  }
}

export const judgeTabs = new JudgeTabsStore();
