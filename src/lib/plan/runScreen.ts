/**
 * Runner v2's run screen (docs/RUNNER-V2.md section 10): what the core's `plan_run_v2_screen` and
 * `plan_run_v2_timeline` give, and the pure helpers the window shows it with. Spend is information only: it is never
 * a question and never a limit.
 */
import { formatCost } from "$lib/agent/events";

export interface RunLine {
  id: string;
  status: string;
  startedAt: number;
  endedAt: number | null;
}

export interface Doing {
  step: string;
  title: string;
  model: string;
  since: number | null;
  /** The step's newest timeline line in this run. */
  now: string;
  actor: string;
  at: number | null;
}

export type WaitingKind = "start_form" | "blocker" | "change" | "limit" | "outage" | "set_aside";

export interface Waiting {
  kind: WaitingKind;
  step: string;
  text: string;
  /** The owner's part ("" when the run waits it out by itself). */
  yours: string;
  inbox: string | null;
}

export interface Spend {
  step: string;
  title: string;
  status: string;
  runUsd: number;
  usd: number;
  atWork: boolean;
}

export interface RunScreen {
  planId: number;
  title: string;
  planStatus: string;
  run: RunLine | null;
  doing: Doing[];
  waiting: Waiting[];
  spend: Spend[];
  runUsd: number;
  usd: number;
  lastEvent: number;
  /** The owner's remembered decisions that hold for this plan (newest first; missing from an older core). */
  decisions?: DecisionLine[];
  /** What the plan's judge settled alone in the newest run (missing from an older core). */
  judged?: import("./runReport").Judged[];
}

/** A remembered owner decision: a grant or a "no" the runner follows until the owner takes it back. */
export interface DecisionLine {
  id: number;
  text: string;
  words: string;
  saidNo: boolean;
  /** Given in another plan of the project, for the whole project. */
  otherPlan: boolean;
}

export interface TimelineLine {
  id: number;
  at: number;
  runId: string | null;
  actor: string;
  event: string;
  step: string;
  text: string;
}

export interface TimelinePage {
  lines: TimelineLine[];
  moreBefore: boolean;
}

/** Whether the screen should keep reading: a run is at work. */
export function live(s: RunScreen | null): boolean {
  return s?.run?.status === "running";
}

/** A time of day from seconds since 1970, as the timeline shows it ("14:02"). */
export function clock(at: number, tz?: string): string {
  return new Date(at * 1000).toLocaleTimeString("en-GB", { hour: "2-digit", minute: "2-digit", timeZone: tz });
}

/** How long since `at` (seconds), in plain words. */
export function since(at: number, now: number): string {
  const s = Math.max(0, Math.floor(now - at));
  if (s < 60) return "just now";
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min`;
  const h = Math.floor(m / 60);
  return `${h} h ${m % 60} min`;
}

/** The screen's first line: whether the plan's run is at work, and since when. */
export function headline(s: RunScreen, now: number): string {
  if (!s.run) return "Not run yet.";
  if (s.run.status === "running") return `Running for ${since(s.run.startedAt, now)}.`;
  const words = s.run.status.replace(/_/g, " ");
  return `The last run ended: ${words}.`;
}

/** One "doing now" line. */
export function doingLine(d: Doing): string {
  const model = d.model ? ` · ${d.model}` : "";
  return `Step ${d.step} · ${d.title}${model}: ${d.now}`;
}

const WAITING_TITLES: Record<WaitingKind, string> = {
  start_form: "Start form",
  blocker: "Needs you",
  change: "Plan change",
  limit: "Usage limit",
  outage: "Model provider down",
  set_aside: "Set aside",
};

/** The short title of a waiting line. */
export function waitingTitle(w: Waiting): string {
  const title = WAITING_TITLES[w.kind] ?? w.kind.replace(/_/g, " ");
  return w.step ? `${title} · step ${w.step}` : title;
}

/** What the owner can do about a waiting line, or the plain note that the run goes on by itself. */
export function waitingYours(w: Waiting): string {
  if (w.yours) return w.yours;
  if (w.kind === "limit" || w.kind === "outage") return "Nothing to do: the run goes on by itself.";
  return "";
}

/** One step's spend, as information. */
export function spendLine(p: Spend): string {
  const now = p.atWork ? " (at work)" : "";
  const before = p.usd > p.runUsd ? ` · ${formatCost(p.usd)} in all runs` : "";
  return `Step ${p.step} · ${p.title}${now}: ${formatCost(p.runUsd)} this run${before}`;
}

/** The whole plan's spend, as information. */
export function spendTotal(s: RunScreen): string {
  const before = s.usd > s.runUsd ? ` · ${formatCost(s.usd)} in all runs` : "";
  return `Spent ${formatCost(s.runUsd)} this run${before}`;
}

/** New lines added to the ones shown: kept in id order, none twice. */
export function mergeLines(shown: TimelineLine[], more: TimelineLine[]): TimelineLine[] {
  const byId = new Map<number, TimelineLine>();
  for (const l of shown) byId.set(l.id, l);
  for (const l of more) byId.set(l.id, l);
  return [...byId.values()].sort((a, b) => a.id - b.id);
}

/** The newest id shown (0 when none), to read only what came after it. */
export function newestId(lines: TimelineLine[]): number {
  return lines.reduce((n, l) => Math.max(n, l.id), 0);
}

export interface TimelineGroup {
  /** The run id, or "" for lines outside a run (the plan's interview, start form, changes). */
  runId: string;
  title: string;
  lines: TimelineLine[];
}

/** The lines in groups, one per run in the order they came (lines outside a run make their own group). */
export function groups(lines: TimelineLine[], current: string | null): TimelineGroup[] {
  const out: TimelineGroup[] = [];
  for (const l of lines) {
    const id = l.runId ?? "";
    const last = out[out.length - 1];
    if (last && last.runId === id) {
      last.lines.push(l);
    } else {
      out.push({ runId: id, title: groupTitle(id, current), lines: [l] });
    }
  }
  return out;
}

function groupTitle(runId: string, current: string | null): string {
  if (!runId) return "Plan";
  return runId === current ? "This run" : `Run ${runId.slice(0, 8)}`;
}

/** A timeline line as one row: time, who, step and what happened. */
export function lineText(l: TimelineLine, tz?: string): string {
  const step = l.step ? ` · step ${l.step}` : "";
  return `${clock(l.at, tz)}  ${l.actor}${step}  ${l.text}`;
}
