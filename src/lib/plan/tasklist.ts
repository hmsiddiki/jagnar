/**
 * Reads and edits Markdown task lists such as DEVELOPMENT-TASKLIST.md:
 *
 *   ## Section
 *   - [ ] **12. Step title** (a note that may continue
 *     on the next line)
 *     - detail
 *     - Model: claude-opus-5-5
 *     - Needs: 10, 11, docs/OTHER-PLAN.md#4
 *     - Skipped: (written by a plan run: why it skipped the step)
 *
 * Edits change only the lines they must; everything else in the file stays exactly as it was, line endings included.
 */

export type StepStatus = " " | "-" | "x" | "!";

export const STATUS_ORDER: StepStatus[] = [" ", "-", "x", "!"];

export const STATUS_LABELS: Record<StepStatus, string> = {
  " ": "Not started",
  "-": "In progress",
  x: "Done",
  "!": "Blocked",
};

export interface Step {
  /** Index of the step's line in the file. */
  line: number;
  status: StepStatus;
  /** For example "82" or "45e"; null when the step has no number. */
  number: string | null;
  title: string;
  /** Text after the title, including continuation lines, for example "(Plan D, step 1 of 8)". */
  note: string;
  /** Detail lines under the step, without their leading indentation. */
  details: string[];
  model: string | null;
  /** What the step needs done first (its "- Needs:" line): step numbers, or "file#number" in another plan. */
  needs?: string[];
  /** First line after the step and its details. */
  end: number;
  section: string;
}

export interface Section {
  title: string;
  level: number;
  line: number;
  steps: Step[];
}

export interface Plan {
  sections: Section[];
  steps: Step[];
  eol: "\n" | "\r\n";
}

const STEP_RE = /^( ?)- \[([ xX!-])\] (.*)$/;
const HEADING_RE = /^(#{1,6})\s+(.*?)\s*#*\s*$/;
const MODEL_RE = /^\s+- Model:\s*(\S+)\s*$/i;
const NEEDS_RE = /^- Needs:\s*(.+)$/i;
const SKIPPED_RE = /^\s+- Skipped:/i;
const TITLE_RE = /^\*\*(?:(\d+[a-z]?(?:-\d+)?)\.\s+)?(.+?)\*\*\s*(.*)$/;
/** A step written without bold: "1a. Title". */
const PLAIN_NUMBER_RE = /^(\d+[a-z]?(?:-\d+)?)\.\s+(.+)$/;

export function splitLines(text: string): { lines: string[]; eol: "\n" | "\r\n" } {
  const eol = text.includes("\r\n") ? "\r\n" : "\n";
  return { lines: text.split(/\r?\n/), eol };
}

const indentOf = (line: string) => line.length - line.trimStart().length;
const isListItem = (trimmed: string) => /^([-*+]|\d+\.)\s/.test(trimmed);

export function parsePlan(text: string): Plan {
  const { lines, eol } = splitLines(text);
  const sections: Section[] = [];
  const steps: Step[] = [];
  let section: Section = { title: "", level: 0, line: -1, steps: [] };
  sections.push(section);

  for (let i = 0; i < lines.length; i++) {
    const heading = HEADING_RE.exec(lines[i]);
    if (heading) {
      section = { title: heading[2], level: heading[1].length, line: i, steps: [] };
      sections.push(section);
      continue;
    }
    const m = STEP_RE.exec(lines[i]);
    if (!m) continue;

    const status = (m[2] === "X" ? "x" : m[2]) as StepStatus;
    const t = TITLE_RE.exec(m[3]);
    let number: string | null = null;
    let title = m[3].trim();
    let note = "";
    if (t) {
      number = t[1] ?? null;
      title = t[2].trim();
      note = t[3].trim();
    } else {
      const p = PLAIN_NUMBER_RE.exec(title);
      if (p) {
        number = p[1];
        title = p[2].trim();
      }
    }

    // Continuation of the step's own line, then details, until an unindented line or a heading.
    let j = i + 1;
    while (j < lines.length && lines[j].trim() && indentOf(lines[j]) >= 2 && !isListItem(lines[j].trim())) {
      note = `${note} ${lines[j].trim()}`.trim();
      j++;
    }
    const details: string[] = [];
    let model: string | null = null;
    let end = j;
    for (; j < lines.length; j++) {
      const line = lines[j];
      if (!line.trim()) continue;
      if (indentOf(line) < 2 || HEADING_RE.test(line)) break;
      const mm = MODEL_RE.exec(line);
      if (mm && model === null) model = mm[1];
      else details.push(line.replace(/^ {2}/, ""));
      end = j + 1;
    }

    const needsLine = details.map((d) => NEEDS_RE.exec(d.trim())).find((m) => m);
    const needs = needsLine
      ? needsLine[1]
          .split(/[,\s]+/)
          .map((t) => t.trim())
          .filter(Boolean)
      : [];
    const step: Step = { line: i, status, number, title, note, details, model, needs, end, section: section.title };
    steps.push(step);
    section.steps.push(step);
    i = end - 1;
  }

  return { sections: sections.filter((s) => s.steps.length > 0 || s.line >= 0), steps, eol };
}

function join(lines: string[], eol: string): string {
  return lines.join(eol);
}

/** The step at `line` in freshly parsed text, refusing if the file no longer has a step there. */
function stepAt(text: string, line: number, expectTitle?: string): { plan: Plan; step: Step; lines: string[] } {
  const plan = parsePlan(text);
  const step = plan.steps.find((s) => s.line === line);
  if (!step || (expectTitle !== undefined && step.title !== expectTitle)) {
    throw new Error("The task list changed since it was shown. It has been reloaded; try again.");
  }
  return { plan, step, lines: splitLines(text).lines };
}

export function setStepStatus(text: string, line: number, status: StepStatus, expectTitle?: string): string {
  const { plan, lines } = stepAt(text, line, expectTitle);
  lines[line] = lines[line].replace(/^( ?- \[)[ xX!-](\])/, `$1${status}$2`);
  return join(lines, plan.eol);
}

export function setStepTitle(text: string, line: number, title: string, expectTitle?: string): string {
  const clean = title.replace(/\s+/g, " ").replace(/\*\*/g, "").trim();
  if (!clean) throw new Error("A step needs a title.");
  const { plan, step, lines } = stepAt(text, line, expectTitle);
  const prefix = /^( ?- \[[ xX!-]\] )/.exec(lines[line])![1];
  const rest = lines[line].slice(prefix.length);
  if (TITLE_RE.test(rest)) {
    const num = step.number ? `${step.number}. ` : "";
    const after = TITLE_RE.exec(rest)![3];
    lines[line] = `${prefix}**${num}${clean}**${after ? ` ${after}` : ""}`;
  } else {
    lines[line] = `${prefix}${step.number ? `${step.number}. ` : ""}${clean}`;
  }
  return join(lines, plan.eol);
}

/** Sets, changes or (with null) removes the step's "- Model:" line. */
export function setStepModel(text: string, line: number, model: string | null, expectTitle?: string): string {
  const value = model?.trim() || null;
  if (value && /\s/.test(value)) throw new Error("A model name has no spaces.");
  const { plan, step, lines } = stepAt(text, line, expectTitle);
  const existing = lines.findIndex((l, i) => i > line && i < step.end && MODEL_RE.test(l));
  if (existing >= 0) {
    if (value) lines[existing] = lines[existing].replace(MODEL_RE, `  - Model: ${value}`);
    else lines.splice(existing, 1);
  } else if (value) {
    let at = line + 1;
    while (at < lines.length && lines[at].trim() && indentOf(lines[at]) >= 2 && !isListItem(lines[at].trim())) at++;
    lines.splice(at, 0, `  - Model: ${value}`);
  }
  return join(lines, plan.eol);
}

/**
 * Sets, changes or (with null) removes the step's "- Skipped:" line: why a plan run skipped it (24f). A later run
 * that finishes the step removes it.
 */
/**
 * Writes order decisions ("run `step` after `after`") as Needs lines: only steps in this plan, and never one that
 * would make steps wait for each other in a circle. Answers the new text and what was written.
 */
export function addOrderNeeds(
  text: string,
  order: { step: string; after: string[] }[],
): { text: string; added: { step: string; after: string[] }[] } {
  const steps = parsePlan(text).steps;
  const byNumber = new Map(steps.filter((s) => s.number).map((s) => [s.number as string, s]));
  const needs = new Map(steps.filter((s) => s.number).map((s) => [s.number as string, new Set(s.needs)]));
  /** Whether `from` already waits for `to`, through any Needs lines. */
  const waits = (from: string, to: string, seen = new Set<string>()): boolean => {
    if (from === to) return true;
    if (seen.has(from)) return false;
    seen.add(from);
    return [...(needs.get(from) ?? [])].some((n) => waits(n, to, seen));
  };
  const added: { step: string; after: string[] }[] = [];
  for (const o of order) {
    if (!byNumber.has(o.step)) continue;
    const after = o.after.filter((a) => byNumber.has(a) && !needs.get(o.step)!.has(a) && !waits(a, o.step));
    for (const a of after) needs.get(o.step)!.add(a);
    if (after.length) added.push({ step: o.step, after });
  }
  // From the bottom up: a Needs line added to a step moves the lines below it.
  let out = text;
  for (const a of [...added].sort((x, y) => byNumber.get(y.step)!.line - byNumber.get(x.step)!.line))
    out = addStepNeeds(out, byNumber.get(a.step)!.line, a.after);
  return { text: out, added };
}

/**
 * Adds step labels to the step's "- Needs:" line (R2e g: an order decision of the check before a run), writing the
 * line when the step has none. Labels it already needs are not repeated.
 */
export function addStepNeeds(text: string, line: number, labels: string[], expectTitle?: string): string {
  const { plan, step, lines } = stepAt(text, line, expectTitle);
  const existing = lines.findIndex((l, i) => i > line && i < step.end && NEEDS_RE.test(l.trim()));
  const had =
    existing >= 0
      ? NEEDS_RE.exec(lines[existing].trim())![1]
          .split(",")
          .map((x) => x.trim())
          .filter(Boolean)
      : [];
  const all = [...had, ...labels.map((l) => l.trim()).filter((l) => l && !had.includes(l))];
  if (all.length === had.length) return text;
  const unique = [...new Set(all)];
  const indent = existing >= 0 ? lines[existing].slice(0, indentOf(lines[existing])) : "  ";
  if (existing >= 0) lines[existing] = `${indent}- Needs: ${unique.join(", ")}`;
  else {
    let at = line + 1;
    while (at < lines.length && lines[at].trim() && indentOf(lines[at]) >= 2 && !SKIPPED_RE.test(lines[at])) at++;
    lines.splice(at, 0, `  - Needs: ${unique.join(", ")}`);
  }
  return join(lines, plan.eol);
}

export function nextStatus(status: StepStatus): StepStatus {
  return STATUS_ORDER[(STATUS_ORDER.indexOf(status) + 1) % STATUS_ORDER.length];
}

/** Folders whose files are copies or someone else's code, never the user's plans. */
const NOT_PLANS = /(^|\/)(node_modules|vendor|backups?|\.history)\//i;

/** Files in a project that look like task lists, the most likely first. */
export function findTaskLists(paths: string[]): string[] {
  const re = /(^|\/)[^/]*(task[-_ ]?list|todo|plan|roadmap)[^/]*\.md$/i;
  return paths
    .filter((p) => re.test(p) && !NOT_PLANS.test(p) && !/\.archive\.md$/i.test(p))
    .sort((a, b) => a.split("/").length - b.split("/").length || a.localeCompare(b));
}

/** A line of the retro's follow-ups: "- [ ] **RF-d0e003e98a36** (plan ..., run ...): ...". It has no step number. */
const FOLLOW_UP_RE = /^ ?- \[[ xX!-]\] \*\*RF-[0-9a-f]+\*\*/;

/** A file that holds only a run's retro follow-ups (RF- ids): checkbox lines, none of them a numbered step. */
export function isFollowUpsOnly(text: string): boolean {
  const lines = splitLines(text).lines;
  if (!lines.some((l) => FOLLOW_UP_RE.test(l))) return false;
  return !parsePlan(text).steps.some((s) => s.number !== null);
}

/** A file without a single numbered step (notes, a plain list): there is nothing in it to run. */
export function hasNoSteps(text: string): boolean {
  return !parsePlan(text).steps.some((s) => s.number !== null);
}

/**
 * The plan to open first: the one last opened by the owner, else one a plan run has a record of, else a file with
 * numbered steps (PLAN.md before other names), else PLAN.md; a file of retro follow-ups only is never the default
 * (it stays in the list to choose).
 */
export function pickDefaultPlan(
  candidates: string[],
  opts: {
    saved?: string | null;
    withRuns?: string[];
    followUpsOnly?: (path: string) => boolean;
    noSteps?: (path: string) => boolean;
  },
): string {
  const followUps = opts.followUpsOnly ?? (() => false);
  const noSteps = opts.noSteps ?? (() => false);
  if (opts.saved && candidates.includes(opts.saved)) return opts.saved;
  const base = (p: string) => p.slice(p.lastIndexOf("/") + 1).toLowerCase();
  const ok = candidates.filter((p) => !followUps(p));
  const ran = ok.find((p) => opts.withRuns?.includes(p));
  if (ran) return ran;
  const withSteps = ok.filter((p) => !noSteps(p));
  return (
    withSteps.find((p) => base(p) === "plan.md") ??
    withSteps[0] ??
    ok.find((p) => base(p) === "plan.md") ??
    ok[0] ??
    candidates[0] ??
    ""
  );
}
