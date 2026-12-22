/**
 * The Organiser page's plain logic (PLAN-VOICE-HANDS 29, owner 2026-12-22): reminders grouped by day (overdue, today,
 * this week, later, done), tasks grouped by project, the project filter, the Today overview and the quick add line.
 * Days are the machine's local days, so "today" ends at local midnight.
 */
import type { NewTask, Task } from "$lib/stores/tasks.svelte";

const HOUR = 3_600_000;
const DAY = 24 * HOUR;

/** The project filter: "all", "none" (not in a project) or a project id. */
export type ProjectFilter = string;

/** Local midnight at the start of the day `ms` is in, moved `days` days on (daylight saving safe). */
export function dayStart(ms: number, days = 0): number {
  const d = new Date(ms);
  return new Date(d.getFullYear(), d.getMonth(), d.getDate() + days).getTime();
}

/** Whether an item's project passes the filter. */
export function matchesProject(projectId: string | null | undefined, filter: ProjectFilter): boolean {
  if (filter === "all") return true;
  if (filter === "none") return !projectId;
  return projectId === filter;
}

/** The project a new item takes from the filter: one project picked = that one, else none. */
export function projectOfFilter(filter: ProjectFilter): string | null {
  return filter === "all" || filter === "none" ? null : filter;
}

export type DayBucket = "overdue" | "today" | "week" | "later";

/** Where a time falls from `now`: passed, later today, in the next 6 days after today, or later. */
export function dayBucket(at: number, now: number): DayBucket {
  if (at < now) return "overdue";
  if (at < dayStart(now, 1)) return "today";
  if (at < dayStart(now, 7)) return "week";
  return "later";
}

export interface ReminderGroups {
  overdue: Task[];
  today: Task[];
  week: Task[];
  later: Task[];
  done: Task[];
}

const byNext = (a: Task, b: Task) => (a.nextAt ?? Infinity) - (b.nextAt ?? Infinity) || b.createdAt - a.createdAt;

/**
 * Reminders by day. Finished ones (a one-off that came) go to Done, newest first; paused ones and ones with no next
 * time go to Later.
 */
export function groupReminders(list: Task[], now: number): ReminderGroups {
  const g: ReminderGroups = { overdue: [], today: [], week: [], later: [], done: [] };
  for (const t of list) {
    if (t.kind !== "reminder") continue;
    if (t.state === "done") g.done.push(t);
    else if (t.state !== "on" || t.nextAt == null) g.later.push(t);
    else g[dayBucket(t.nextAt, now)].push(t);
  }
  for (const k of ["overdue", "today", "week", "later"] as const) g[k].sort(byNext);
  g.done.sort((a, b) => (b.lastAt ?? b.updatedAt) - (a.lastAt ?? a.updatedAt));
  return g;
}

export interface ProjectGroup {
  /** null: not in a project. */
  projectId: string | null;
  items: Task[];
}

/**
 * Tasks by project, in the order of `projectOrder` (the projects list); projects not in it after those, and the
 * group "not in a project" last. Within a group the next to run comes first.
 */
export function groupByProject(list: Task[], projectOrder: string[]): ProjectGroup[] {
  const groups = new Map<string | null, Task[]>();
  for (const t of list) {
    const key = t.projectId || null;
    groups.set(key, [...(groups.get(key) ?? []), t]);
  }
  const rank = (id: string | null) => {
    if (id === null) return Infinity;
    const i = projectOrder.indexOf(id);
    return i < 0 ? projectOrder.length : i;
  };
  return [...groups.entries()]
    .sort(([a], [b]) => rank(a) - rank(b))
    .map(([projectId, items]) => ({ projectId, items: [...items].sort(byNext) }));
}

export interface TodayView {
  running: Task[];
  failed: Task[];
  overdue: Task[];
  today: Task[];
  week: Task[];
  /** Added by voice in the last day and not shown above. */
  byVoice: Task[];
}

/**
 * The Today overview: tasks running now and tasks whose last run failed, reminders overdue, due today and in the next
 * 7 days, and what the voice added in the last day. Each item shows once, in the first part it belongs to.
 * `waitingIds`: reminders already waiting in the Inbox for Done or Snooze (shown apart, so left out here).
 */
export function todayView(list: Task[], now: number, waitingIds: Set<string> = new Set()): TodayView {
  const tasks = list.filter((t) => t.kind === "task");
  const running = tasks.filter((t) => t.running);
  const failed = tasks.filter((t) => !t.running && t.lastOk === false && t.state !== "done");
  const g = groupReminders(
    list.filter((t) => !waitingIds.has(t.id)),
    now,
  );
  const shown = new Set([...running, ...failed, ...g.overdue, ...g.today, ...g.week].map((t) => t.id));
  const byVoice = list
    .filter((t) => t.from === "voice" && t.createdAt >= now - DAY && !shown.has(t.id) && !waitingIds.has(t.id))
    .sort((a, b) => b.createdAt - a.createdAt);
  return { running, failed, overdue: g.overdue, today: g.today, week: g.week, byVoice };
}

/** The quick add line's first time: in an hour, on the next 5 minutes. */
export function inAnHour(now: number): number {
  return Math.ceil((now + HOUR) / 300_000) * 300_000;
}

/** The quick add line as a reminder, or what is missing. `at`: the datetime-local box's value. */
export function quickReminder(words: string, at: string, filter: ProjectFilter): NewTask | string {
  const text = words.trim();
  if (!text) return "What should the reminder say?";
  const when = at ? new Date(at).getTime() : NaN;
  if (Number.isNaN(when)) return "When should it come?";
  return {
    kind: "reminder",
    title: text,
    projectId: projectOfFilter(filter),
    jobs: [{ kind: "remind", text }],
    schedule: { kind: "once", at: when },
  };
}
