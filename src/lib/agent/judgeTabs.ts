// The chat pane's tabs for a project (PLAN-JUDGE-CHAT step 6): the shown chat plus pinned judge tabs, one per plan.
// Switching or closing a tab never stops the judge or the run; the tabs are kept per project across restarts.

export interface JudgeTab {
  planId: number;
  /** "Judge: <plan title or file>". */
  title: string;
}

export interface ProjectTabs {
  tabs: JudgeTab[];
  /** The judge tab shown (its plan id), or null: the chat is shown. */
  active: number | null;
}

/** Every project's tabs, by project id. */
export type AllTabs = Record<string, ProjectTabs>;

export const JUDGE_TABS_KEY = "jagnar.judgeTabs.v1";

export const NO_TABS: ProjectTabs = { tabs: [], active: null };

/** The tab title for a plan: its title, else its file. */
export function judgeTitle(planTitle: string | null | undefined, file?: string | null): string {
  return `Judge: ${planTitle?.trim() || file?.trim() || "plan"}`;
}

export function tabsOf(all: AllTabs, projectId: string): ProjectTabs {
  return all[projectId] ?? NO_TABS;
}

/** Opens a plan's judge tab, or focuses it when it is open already (a newer title replaces the old one). */
export function openTab(all: AllTabs, projectId: string, planId: number, title: string): AllTabs {
  const p = tabsOf(all, projectId);
  const has = p.tabs.some((t) => t.planId === planId);
  const tabs = has
    ? p.tabs.map((t) => (t.planId === planId && title ? { ...t, title } : t))
    : [...p.tabs, { planId, title }];
  return { ...all, [projectId]: { tabs, active: planId } };
}

/** Shows an open judge tab (nothing changes for a tab not open). */
export function focusTab(all: AllTabs, projectId: string, planId: number): AllTabs {
  const p = tabsOf(all, projectId);
  if (!p.tabs.some((t) => t.planId === planId) || p.active === planId) return all;
  return { ...all, [projectId]: { ...p, active: planId } };
}

/** Shows the chat again (the judge tabs stay). */
export function showChat(all: AllTabs, projectId: string): AllTabs {
  const p = tabsOf(all, projectId);
  if (p.active === null) return all;
  return { ...all, [projectId]: { ...p, active: null } };
}

/** Closes a judge tab; when it was shown, the chat is shown. The judge and its run go on. */
export function closeTab(all: AllTabs, projectId: string, planId: number): AllTabs {
  const p = tabsOf(all, projectId);
  if (!p.tabs.some((t) => t.planId === planId)) return all;
  const tabs = p.tabs.filter((t) => t.planId !== planId);
  const next = { ...all };
  if (tabs.length) next[projectId] = { tabs, active: p.active === planId ? null : p.active };
  else delete next[projectId];
  return next;
}

/** The kept tabs read back; anything malformed is left out. */
export function parseTabs(raw: string | null): AllTabs {
  if (!raw) return {};
  let v: unknown;
  try {
    v = JSON.parse(raw);
  } catch {
    return {};
  }
  if (!v || typeof v !== "object" || Array.isArray(v)) return {};
  const all: AllTabs = {};
  for (const [projectId, p] of Object.entries(v as Record<string, unknown>)) {
    const list = (p as { tabs?: unknown })?.tabs;
    if (!Array.isArray(list)) continue;
    const tabs = list
      .filter(
        (t): t is JudgeTab =>
          !!t && Number.isInteger((t as JudgeTab).planId) && typeof (t as JudgeTab).title === "string",
      )
      .map((t) => ({ planId: t.planId, title: t.title }));
    if (!tabs.length) continue;
    const a = (p as { active?: unknown }).active;
    const active = typeof a === "number" && tabs.some((t) => t.planId === a) ? a : null;
    all[projectId] = { tabs, active };
  }
  return all;
}

/** A judge question's Inbox item opens its plan's judge tab: the project, plan and title it names, else null. */
export function judgeTabOf(item: {
  source?: unknown;
  form?: { type?: string; chat?: string } | null;
}): { projectId: string; planId: number; title: string } | null {
  const s = item.source as { kind?: string; project?: unknown; planId?: unknown } | null | undefined;
  if (!s || s.kind !== "judge-question") return null;
  if (typeof s.project !== "string" || !s.project || !Number.isInteger(s.planId)) return null;
  const chat = typeof item.form?.chat === "string" ? item.form.chat : "";
  return {
    projectId: s.project,
    planId: s.planId as number,
    title: chat.startsWith("Judge: ") ? chat : judgeTitle(chat),
  };
}
