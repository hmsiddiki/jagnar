/**
 * Runner v2's run screen (docs/RUNNER-V2.md section 10): what the core's `plan_run_v2_screen` and
 * `plan_run_v2_timeline` give, and the pure helpers the window shows it with. Spend is information only: it is never
 * a question and never a limit.
 */
import { formatCost, formatTokens } from "$lib/agent/events";
import { duration } from "./runReport";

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
  /** The piece of the step at work now ("Step 3 · piece 2/4: <title>"), when the step was split. */
  piece?: string | null;
  /** The lane the step works in (from 1), when the run works with lanes (missing from an older core). */
  lane?: number | null;
}

export type WaitingKind = "start_form" | "blocker" | "change" | "limit" | "outage" | "set_aside" | "owner_step";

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
  /** The tokens its turns used in this run, and the seconds its agent worked in it (missing from an older core). */
  runTokens?: number;
  runSecs?: number;
  /** The slim meter of the step in this run (missing from an older core). */
  meter?: Meter;
}

/** What a step or a run used: sessions, tokens by kind, start-up size, index reads, fetched-back cuts. */
export interface Meter {
  sessions: number;
  input: number;
  cacheWrite: number;
  cacheRead: number;
  output: number;
  usd: number;
  startMax: number;
  indexCalls: number;
  wholeReads: number;
  outlined: number;
  fetchedBack: number;
}

export interface RunScreen {
  planId: number;
  title: string;
  planStatus: string;
  run: RunLine | null;
  doing: Doing[];
  waiting: Waiting[];
  spend: Spend[];
  /** The slim meter of the run over all its steps (missing from an older core). */
  meter?: Meter;
  runUsd: number;
  usd: number;
  lastEvent: number;
  /** The owner's remembered decisions that hold for this plan (newest first; missing from an older core). */
  decisions?: DecisionLine[];
  /** What the plan's judge settled alone in the newest run (missing from an older core). */
  judged?: import("./runReport").Judged[];
  /** Steps set aside that wait for no answer: the Plan view offers Try again and Skip on them (missing from an older core). */
  setAside?: string[];
  /** Steps that wait for the owner (left open, or the owner chose to do them). */
  forOwner?: string[];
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
  return `Step ${d.step} · ${d.title}${model}: ${plainText(d.now, "", d.step)}`;
}

const WAITING_TITLES: Record<WaitingKind, string> = {
  start_form: "Start form",
  blocker: "Needs you",
  change: "Plan change",
  limit: "Usage limit",
  outage: "Model provider down",
  set_aside: "Set aside",
  owner_step: "Waiting for you",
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
  return `Step ${p.step} · ${p.title}${now}: ${formatCost(p.runUsd)} this run${used(p.runTokens, p.runSecs)}${before}`;
}

/** One plain meter line: "2 sessions, start 23k · input 1.4k · cache write 600 · cache read 10k · output 200 ·
 * index 2, whole reads 2 (2 outlined) · fetched back 2"; "" when nothing was kept. */
export function meterLine(m?: Meter): string {
  if (!m) return "";
  const t = formatTokens;
  const tokens = m.input + m.cacheWrite + m.cacheRead + m.output;
  if (!m.sessions && !tokens && !m.indexCalls && !m.wholeReads && !m.fetchedBack) return "";
  const parts: string[] = [];
  const s = `${m.sessions} session${m.sessions === 1 ? "" : "s"}`;
  parts.push(m.startMax ? `${s}, start ${t(m.startMax)}` : s);
  if (tokens) {
    parts.push(`input ${t(m.input)}`, `cache write ${t(m.cacheWrite)}`, `cache read ${t(m.cacheRead)}`);
    parts.push(`output ${t(m.output)}`);
  }
  const outlined = m.outlined ? ` (${m.outlined} outlined)` : "";
  parts.push(`index ${m.indexCalls}, whole reads ${m.wholeReads}${outlined}`);
  if (m.fetchedBack) parts.push(`fetched back ${m.fetchedBack}`);
  return parts.join(" · ");
}

/** What turns used beside their cost: " · 12k tokens · 4 min" (nothing when none was kept). */
export function used(tokens?: number, secs?: number): string {
  const parts: string[] = [];
  if (tokens) parts.push(`${formatTokens(tokens)} tokens`);
  if (secs) parts.push(duration(secs));
  return parts.map((p) => ` · ${p}`).join("");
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

/**
 * The lines in groups, one per run in the order the runs first came; lines outside a run make one "Plan" group. A
 * plan line written while a run works joins the Plan group, so the run's own group never splits in two.
 */
export function groups(lines: TimelineLine[], current: string | null): TimelineGroup[] {
  const out: TimelineGroup[] = [];
  const byId = new Map<string, TimelineGroup>();
  for (const l of lines) {
    const id = l.runId ?? "";
    const known = byId.get(id);
    if (known) {
      known.lines.push(l);
    } else {
      const g = { runId: id, title: groupTitle(id, current), lines: [l] };
      byId.set(id, g);
      out.push(g);
    }
  }
  return out;
}

function groupTitle(runId: string, current: string | null): string {
  if (!runId) return "Plan";
  return runId === current ? "This run" : `Run ${runId.slice(0, 8)}`;
}

/** A timeline line as one row with everything the core wrote: time, who, step and what happened. */
export function lineText(l: TimelineLine, tz?: string): string {
  const step = l.step ? ` · step ${l.step}` : "";
  return `${clock(l.at, tz)}  ${l.actor}${step}  ${l.text}`;
}

/** How many of the newest lines the folded run view shows. */
export const FOLDED_LINES = 5;

/** The newest lines of the run at work (or of the whole timeline when there is no run), for the folded view. */
export function latestLines(lines: TimelineLine[], current: string | null, n: number = FOLDED_LINES): TimelineLine[] {
  const own = current ? lines.filter((l) => l.runId === current) : [];
  const from = own.length ? own : lines;
  return from.slice(Math.max(0, from.length - n));
}

/**
 * Whether the run view shows at all. Folding never takes part: a folded view still shows its newest lines, and a
 * run at work keeps the view even before its first line.
 */
export function viewShown(isV2: boolean, screen: RunScreen | null, lines: TimelineLine[]): boolean {
  if (!isV2 || !screen) return false;
  return screen.run !== null || screen.waiting.length > 0 || lines.length > 0 || (screen.decisions?.length ?? 0) > 0;
}

/**
 * What the view keeps after a failed read: while it reads again and again (a run at work), one failed read keeps
 * what it showed, so the view never disappears in the middle of a run; a fresh read (another plan) shows nothing.
 */
export function afterFailedRead<T>(shown: T, fresh: boolean, empty: T): T {
  return fresh ? empty : shown;
}

const WHO: Record<string, string> = {
  owner: "You",
  judge: "Judge",
  agent: "Agent",
  doctor: "Doctor",
};

/** Lines whose core wording is for the record: the owner reads these words instead. */
const PLAIN_EVENTS: Record<string, (text: string) => string> = {
  run_started: () => "The run started",
  step_done: () => "Done",
  return_point: (t) =>
    /^none\b/i.test(t) ? "No undo point this time; the run goes on" : "Saved an undo point for the whole run",
  copy_first: () => "Works on a copy first",
  inbox_failed: () => "Could not add an item to the Inbox",
};

/** The longest plain line, in characters. */
export const PLAIN_MAX = 90;

const MODEL = /\bclaude-(opus|sonnet|haiku|fable)-(\d+)-(\d+)(?:-\d{6,8})?\b/gi;
const URL_RE = /\bhttps?:\/\/[^\s)`'"]+/gi;
const PATH = /(?:[A-Za-z]:[\\/]|~[\\/]|\.{1,2}[\\/]|[\\/])?(?:[\w.@+-]+[\\/])+[\w.@+-]*/g;
const UUID = /\b[0-9a-f]{8}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{4}-[0-9a-f]{12}\b/gi;
const HEX = /\b(?=[0-9a-f]*\d)(?=[0-9a-f]*[a-f])[0-9a-f]{7,}\b/gi;
const LONG_DIGITS = /(?:\b(?:at|id)\s+)?\b\d{6,}\b/gi;

/** A path as the owner says it: the file's name, or "a folder". Words like "and/or" stay as they are. */
function pathWords(p: string): string {
  const rooted = /^(?:[A-Za-z]:[\\/]|~[\\/]|\.{1,2}[\\/]|[\\/])/.test(p);
  const parts = p.split(/[\\/]/).filter(Boolean);
  const last = parts[parts.length - 1] ?? "";
  const file = /\.[A-Za-z0-9]{1,8}$/.test(last);
  if (!rooted && parts.length < 3 && !file) return p;
  return file ? last : "a folder";
}

/** A web address as the owner says it: "a local page" for the computer's own test server, else its site name. */
function urlWords(u: string): string {
  const host = u.replace(/^https?:\/\//i, "").split(/[/:?#]/)[0] ?? "";
  return /^(localhost|127\.|0\.0\.0\.0|\[::1\])/i.test(host) ? "a local page" : host;
}

/**
 * A timeline reason in short, plain words: no file paths (the file's name at most), no ids, a model by its name, the
 * step's number left out when the row shows it, the first part of the sentence only and at most PLAIN_MAX characters.
 * The full words stay a click away ("Show details").
 */
export function plainText(text: string, event = "", step = ""): string {
  const fixed = PLAIN_EVENTS[event];
  if (fixed) return fixed(text.trim());
  let t = text.trim();
  if (step) t = t.replace(/^step\s+[\w.]+\s*[:,]?\s*/i, "");
  // A command in backticks: kept when short, else named (it may hold paths and its own ";").
  t = t.replace(/`([^`]*)`/g, (_m, code: string) => (code.length <= 30 ? code : "a command"));
  // Only the first part: what happened. The rest (why, what follows) is in the details.
  t = t.split(/;\s+/)[0];
  t = t.replace(
    MODEL,
    (_m, name: string, a: string, b: string) => `${name[0].toUpperCase()}${name.slice(1)} ${a}.${b}`,
  );
  t = t.replace(URL_RE, urlWords);
  t = t.replace(PATH, pathWords);
  t = t.replace(UUID, "").replace(HEX, "").replace(LONG_DIGITS, "");
  t = t
    .replace(/\(\s*\)/g, "")
    .replace(/\s+([,.:)])/g, "$1")
    .replace(/\(\s+/g, "(")
    .replace(/\s{2,}/g, " ")
    .trim()
    .replace(/[,:;]$/, "");
  if (!t) t = event.replace(/_/g, " ");
  if (t.length > PLAIN_MAX) {
    const cut = t.slice(0, PLAIN_MAX - 1);
    const space = cut.lastIndexOf(" ");
    t = `${(space > PLAIN_MAX / 2 ? cut.slice(0, space) : cut).replace(/[,:;.]$/, "")}…`;
  }
  return t ? t[0].toUpperCase() + t.slice(1) : t;
}

/** A timeline line as one short, plain row: time, who (when not the runner), step and what happened. */
export function plainLine(l: TimelineLine, tz?: string): string {
  const who = WHO[l.actor] ? `${WHO[l.actor]}: ` : "";
  const step = l.step ? `Step ${l.step} · ` : "";
  return `${clock(l.at, tz)}  ${step}${who}${plainText(l.text, l.event, l.step)}`;
}

/** One lane of a run with several agents at a time: the step at work in it and that step's newest lines. */
export interface LaneColumn {
  lane: number;
  doing: Doing;
  lines: TimelineLine[];
}

/**
 * The lanes side by side (lanes plan step 8): one column per step at work in a lane, in lane order, each with the
 * step's newest `n` lines of the run at work. Empty when fewer than two steps work in lanes (the one-lane view stays).
 */
export function laneColumns(
  s: RunScreen | null,
  lines: TimelineLine[],
  current: string | null,
  n: number = FOLDED_LINES,
): LaneColumn[] {
  const inLanes = (s?.doing ?? []).filter((d) => d.lane != null);
  if (inLanes.length < 2) return [];
  return inLanes
    .map((d) => {
      const own = lines.filter((l) => l.step === d.step && (!current || l.runId === current));
      return { lane: d.lane as number, doing: d, lines: own.slice(Math.max(0, own.length - n)) };
    })
    .sort((a, b) => a.lane - b.lane);
}
