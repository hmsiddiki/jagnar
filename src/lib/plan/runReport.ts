/**
 * Runner v2's end report (docs/RUNNER-V2.md section 10, "The end report"): what the core's `plan_run_v2_report` gives
 * and the pure helpers the window shows it with, and the owner's end choice (`plan_run_v2_end`): apply the copy, open
 * a PR (only offered when the project has a GitHub remote and gh works) or keep. Cost and time are information only.
 */
import { formatCost, formatTokens } from "$lib/agent/events";
import type { Meter, RunLine, Spend } from "./runScreen";

export interface CheckLine {
  kind: string;
  what: string;
  result: "passed" | "failed" | "eyes" | "not_run" | "not_runnable";
  ran: number | null;
  failed: number | null;
  output: string;
  at: number | null;
}

/** What the judge's or the reviewers' turns used (cost, tokens, seconds). */
export interface AuditUse {
  usd: number;
  tokens: number;
  secs: number;
  turns: number;
}

export interface StepReport {
  step: string;
  title: string;
  status: string;
  doneHere: boolean;
  evidence: string[];
  checks: CheckLine[];
  usd: number;
  secs: number;
  /** The tokens its turns used in this run (missing from an older core). */
  tokens?: number;
  /** What the plan's judge and the reviewers used on this step (missing from an older core). */
  judge?: AuditUse;
  review?: AuditUse;
}

export interface Item {
  step: string;
  text: string;
}

export interface Touched {
  files: { path: string; kind: string }[];
  read: boolean;
  from: string;
}

export interface Risk {
  level: "low" | "medium" | "high";
  reasons: string[];
  how: string;
}

export interface Choice {
  id: "apply" | "pr" | "keep";
  label: string;
  text: string;
}

export interface Chosen {
  choice: string;
  said: string;
  url: string;
  at: number;
}

export interface End {
  choices: Choice[];
  chosen: Chosen | null;
  copy: { id: string; status: string; path: string } | null;
  git: string;
}

/** A project finding the retro kept: a fact added to the plan, or a brief line proposed as a plan change. */
export interface ProjectFinding {
  /** A followup goes into the project's own tasklist; it has no id (0). */
  kind: "fact" | "plan_change" | "followup";
  text: string;
  part: string;
  why: string;
  evidence: number[];
  id: number;
  by: string;
}

/** A runner mistake the retro found, as a baseline scenario. */
export interface Scenario {
  id: string;
  kind: string;
  step: string;
  happened: string;
  evidence: number[];
  mustHold: string;
  key: string;
  by: string;
  written: boolean;
}

/** The retro after the run (core `plan/v2/retro.rs`). */
export interface Retro {
  runId: string;
  project: ProjectFinding[];
  scenarios: Scenario[];
  notTaken: string[];
  readBy: string;
  tasklist: string;
  eventId: number;
}

export interface RunReport {
  planId: number;
  title: string;
  run: RunLine;
  ended: boolean;
  status: string;
  message: string;
  steps: StepReport[];
  setAside: Item[];
  /** Steps that wait for the owner: left open (what is ready), or chosen to be done by the owner (missing from an older core). */
  forOwner?: Item[];
  left: Item[];
  notVerified: Item[];
  /** Claims no proof backed on done steps whose checks all passed: folded, not counted as waiting or risk. */
  uncheckedExtra: Item[];
  known: string[];
  cleanStart: string;
  findings: Item[];
  decisions: Item[];
  eyes: Item[];
  planChecks: CheckLine[];
  spend: Spend[];
  /** The slim meter of the run over all its steps (missing from an older core); each step's is on its spend line. */
  meter?: Meter;
  runUsd: number;
  usd: number;
  secs: number;
  changed: Touched;
  risk: Risk;
  /** The run's retro: null until it has run. */
  retro: Retro | null;
  end: End;
  /** The plan's judge at the run's end: its model, its last verdict and what is still open. */
  judge?: JudgeEnd;
  /** What the plan's judge settled alone in this run (missing from an older core). */
  judged?: Judged[];
}

/** A question the plan's judge settled alone; the owner may overturn it. */
export interface Judged {
  /** The judge's log entry (what an overturn names). */
  entry: number;
  at: number;
  /** The step's number ("" for the plan). */
  step: string;
  kind: string;
  /** The question, in the owner's words. */
  about: string;
  answer: string;
  why: string;
  restsOn: string;
  /** evidence, memory, knowledge, plan, owner ("" when it names nothing). */
  from: string;
  by: string;
  /** The owner's own word that overturned it ("" while it stands). */
  overturned: string;
}

const FROM_WORDS: Record<string, string> = {
  memory: "your memory",
  knowledge: "Jagnar's knowledge",
  plan: "the plan",
  owner: "your own words",
  evidence: "what the runner ran and saw",
};

/** The judge's answer in one line: the question and what it decided. */
export function judgedText(j: Judged): string {
  const where = j.step ? `Step ${j.step}` : "The plan";
  return `${where}: "${j.about}": ${j.answer}`;
}

/** Why the judge decided so and what it rested on, in one line ("" when it said neither). */
export function judgedWhy(j: Judged): string {
  const parts: string[] = [];
  if (j.why) parts.push(`Why: ${j.why}.`);
  if (j.restsOn) {
    const from = FROM_WORDS[j.from];
    parts.push(
      `It rests on ${from ? `${from}: ` : ""}${j.restsOn.replace(/^(memory|knowledge|plan|owner)\s*:\s*/i, "").replace(/\.$/, "")}.`,
    );
  }
  return parts.join(" ");
}

export interface JudgeEnd {
  model: string;
  /** On a free model: it brings more questions to the owner. */
  free: boolean;
  /** Its last verdict on the plan ("" when none was given). */
  verdict: string;
  stillOpen: string[];
}

/** The judge's last verdict in one line ("" when it gave none). */
export function judgeLine(j: JudgeEnd | undefined): string {
  if (!j?.verdict) return "";
  const on = j.model ? ` (on ${j.model}${j.free ? ", a free model: it asks you more often" : ""})` : "";
  return `The judge's last verdict${on}: ${j.verdict}`;
}

/** A length of time in plain words ("40 s", "3 min", "1 h 5 min"). */
export function duration(secs: number): string {
  const s = Math.max(0, Math.floor(secs));
  if (s < 60) return `${s} s`;
  const m = Math.floor(s / 60);
  if (m < 60) return `${m} min`;
  return `${Math.floor(m / 60)} h ${m % 60} min`;
}

/** The report's first line. */
export function reportHeadline(r: RunReport): string {
  if (!r.ended) return "The run is still at work: this is what is known so far.";
  const done = r.steps.filter((s) => s.doneHere).length;
  const words = r.status.replace(/_/g, " ");
  const left = r.setAside.length + (r.forOwner?.length ?? 0) + r.left.length;
  const parts = [`${done} step${done === 1 ? "" : "s"} done in this run`];
  if (left) parts.push(`${left} not done`);
  return `The run ended (${words}): ${parts.join(", ")}. It took ${duration(r.secs)} and cost ${formatCost(r.runUsd)}.`;
}

/** A check and its result in one line. */
export function checkText(c: CheckLine): string {
  const result: Record<CheckLine["result"], string> = {
    passed: "passed",
    failed: "failed",
    eyes: "for a person to check",
    not_run: "not run yet",
    not_runnable: "words only, nothing to run",
  };
  const count = c.ran !== null ? ` (${c.ran} ran, ${c.failed ?? 0} failed)` : "";
  return `${c.what}: ${result[c.result] ?? c.result}${count}`;
}

/** A line that belongs to a step. */
export function itemText(i: Item): string {
  return i.step ? `Step ${i.step}: ${i.text}` : `The plan: ${i.text}`;
}

/** The report's lists that belong to steps, with their titles, in the order the window shows them. */
export function lists(r: RunReport): { title: string; items: Item[] }[] {
  return [
    { title: "Set aside", items: r.setAside },
    { title: "Waiting for you", items: r.forOwner ?? [] },
    { title: "Not done yet", items: r.left },
    { title: "Not proved", items: r.notVerified },
    { title: "Unchecked extra claims", items: r.uncheckedExtra ?? [] },
    { title: "For a person to check", items: r.eyes },
    { title: "Decided for you", items: r.decisions },
    { title: "Review findings", items: r.findings },
    { title: "Still open", items: (r.judge?.stillOpen ?? []).map((text) => ({ step: "", text })) },
  ];
}

/** A step's cost and time in this run, with the judge's and the reviewers' share when they worked on it. */
export function stepCost(s: StepReport): string {
  const tokens = s.tokens ? ` · ${formatTokens(s.tokens)} tokens` : "";
  const own = `${formatCost(s.usd)} · ${duration(s.secs)}${tokens}`;
  const part = (name: string, a?: AuditUse) =>
    a && a.turns > 0 ? [`${name} ${formatCost(a.usd)} · ${formatTokens(a.tokens)} tokens · ${duration(a.secs)}`] : [];
  const audit = [...part("judge", s.judge), ...part("reviews", s.review)];
  return audit.length ? `${own} (${audit.join("; ")})` : own;
}

/** A step's meter in this run, from its spend line (undefined when none was kept). */
export function stepMeter(r: RunReport, step: string): Meter | undefined {
  return r.spend.find((p) => p.step === step)?.meter;
}

/** The merge risk's title. */
export function riskTitle(r: Risk): string {
  return `Merge risk: ${r.level}`;
}

/** What changed, in one line. */
export function changedText(t: Touched): string {
  if (!t.read) return `What changed could not be read: ${t.from}.`;
  if (!t.files.length) return "Nothing changed.";
  const n = t.files.length;
  return `${n} file${n === 1 ? "" : "s"} changed (read from ${t.from}).`;
}

/** What the owner chose, in one line. */
export function chosenText(c: Chosen | null): string {
  return c ? `Your choice: ${c.said}` : "";
}

/** A project finding of the retro in one line. */
export function findingText(p: ProjectFinding): string {
  const what =
    p.kind === "fact"
      ? `Fact kept (${p.id})`
      : p.kind === "followup"
        ? "Follow-up for the project's tasklist"
        : `Brief line proposed (${p.part.replace(/_/g, " ")}, plan change ${p.id}, waits for your confirm)`;
  const why = p.why ? ` Why: ${p.why}` : "";
  return `${what}: ${p.text}.${why} Timeline ${p.evidence.join(", ")}.`;
}

/**
 * The retro's lines with a key each that no two share (bank r71, F51: three followups all have id 0, and keying them
 * by kind and id threw in the window, which then stopped following project clicks).
 */
export function retroRows(r: Retro): { key: string; text: string }[] {
  return [
    ...r.project.map((p, n) => ({ key: `p${n}`, text: findingText(p) })),
    ...r.scenarios.map((s, n) => ({ key: `s${n}`, text: scenarioText(s) })),
  ];
}

/** A baseline scenario of the retro in one line. */
export function scenarioText(s: Scenario): string {
  const step = s.step ? ` (step ${s.step})` : "";
  return `${s.id}${step}: ${s.happened} Must hold: ${s.mustHold} Timeline ${s.evidence.join(", ")}.`;
}

/** How the run ended, in a few words, beside the report's title. */
export function endedText(r: RunReport): string {
  return r.ended ? `The run ended: ${r.status.replace(/_/g, " ")}.` : "The run is still at work.";
}

/** One short line of the report's opening glance. */
export interface GlanceLine {
  kind: "done" | "waiting" | "yours" | "cost";
  text: string;
}

/**
 * The report's opening: a few short lines (what is done, what waits, what the owner must do, what it cost), so a
 * glance is enough to start reading; every detail is folded below them.
 */
export function glance(r: RunReport): GlanceLine[] {
  const out: GlanceLine[] = [];
  const total = r.steps.length;
  const done = r.steps.filter((s) => s.doneHere).length;
  out.push({
    kind: "done",
    text: total ? `Done: ${done} of ${total} step${total === 1 ? "" : "s"} in this run.` : "Done: no steps ran.",
  });

  const waits: string[] = [];
  if (r.setAside.length) waits.push(`${r.setAside.length} set aside`);
  if (r.forOwner?.length) waits.push(`${r.forOwner.length} waiting for you`);
  if (r.left.length) waits.push(`${r.left.length} not done yet`);
  if (r.notVerified.length) waits.push(`${r.notVerified.length} not proved`);
  out.push({ kind: "waiting", text: waits.length ? `Waiting: ${waits.join(", ")}.` : "Waiting: nothing." });

  const yours: string[] = [];
  if (r.eyes.length) yours.push(`check ${r.eyes.length} thing${r.eyes.length === 1 ? "" : "s"} by hand`);
  const open = r.judge?.stillOpen.length ?? 0;
  if (open) yours.push(`look at ${open} open point${open === 1 ? "" : "s"}`);
  if (!r.end.chosen && r.end.choices.length) yours.push("choose what happens to the work (below)");
  let mine = "For you: nothing.";
  if (yours.length) mine = `For you: ${yours.join(", ")}.`;
  else if (r.end.chosen) mine = `For you: nothing. ${chosenText(r.end.chosen)}`;
  out.push({ kind: "yours", text: mine });

  out.push({
    kind: "cost",
    text: `Cost: ${formatCost(r.runUsd)} · took ${duration(r.secs)} · merge risk ${r.risk.level}.`,
  });
  return out;
}

/** The retro's summary line. */
export function retroHeadline(r: Retro): string {
  if (!r.project.length && !r.scenarios.length) return "Nothing to learn from this run.";
  const parts: string[] = [];
  if (r.project.length) parts.push(`${r.project.length} for the project`);
  if (r.scenarios.length) parts.push(`${r.scenarios.length} runner mistake${r.scenarios.length === 1 ? "" : "s"}`);
  return `${parts.join(", ")}; ${r.tasklist}.`;
}
