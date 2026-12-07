/**
 * Runner v2's end report (docs/RUNNER-V2.md section 10, "The end report"): what the core's `plan_run_v2_report` gives
 * and the pure helpers the window shows it with, and the owner's end choice (`plan_run_v2_end`): apply the copy, open
 * a PR (only offered when the project has a GitHub remote and gh works) or keep. Cost and time are information only.
 */
import { formatCost } from "$lib/agent/events";
import type { RunLine, Spend } from "./runScreen";

export interface CheckLine {
  kind: string;
  what: string;
  result: "passed" | "failed" | "eyes" | "not_run" | "not_runnable";
  ran: number | null;
  failed: number | null;
  output: string;
  at: number | null;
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

export interface RunReport {
  planId: number;
  title: string;
  run: RunLine;
  ended: boolean;
  status: string;
  message: string;
  steps: StepReport[];
  setAside: Item[];
  left: Item[];
  notVerified: Item[];
  known: string[];
  cleanStart: string;
  findings: Item[];
  decisions: Item[];
  eyes: Item[];
  planChecks: CheckLine[];
  spend: Spend[];
  runUsd: number;
  usd: number;
  secs: number;
  changed: Touched;
  risk: Risk;
  end: End;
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
  const left = r.setAside.length + r.left.length;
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
    { title: "Not done yet", items: r.left },
    { title: "Not proved", items: r.notVerified },
    { title: "For a person to check", items: r.eyes },
    { title: "Decided for you", items: r.decisions },
    { title: "Review findings", items: r.findings },
  ];
}

/** A step's cost and time in this run. */
export function stepCost(s: StepReport): string {
  return `${formatCost(s.usd)} · ${duration(s.secs)}`;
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
