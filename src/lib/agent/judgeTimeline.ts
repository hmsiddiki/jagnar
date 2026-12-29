// The judge tab's lines (PLAN-JUDGE-CHAT step 6): judge-level lines of a plan read page by page from
// plan_judge_timeline, merged without duplicates, each with a short label for its kind. Step work never shows here.
import type { JudgeLine, JudgePage } from "$lib/api";

/** What the tab holds: the lines read so far (oldest first) and the timeline id to read after next. */
export interface JudgeLog {
  lines: JudgeLine[];
  lastId: number;
}

export const EMPTY_LOG: JudgeLog = { lines: [], lastId: 0 };

/**
 * A page read after `log.lastId` added to the log: lines already held (the same id) are not added twice, the
 * order stays oldest first, and `lastId` never goes back (a late answer to an older read changes nothing).
 */
export function mergePage(log: JudgeLog, page: JudgePage): JudgeLog {
  const seen = new Set(log.lines.map((l) => l.id));
  const fresh = page.lines.filter((l) => !seen.has(l.id));
  const lastId = Math.max(log.lastId, page.lastId, ...fresh.map((l) => l.id));
  if (!fresh.length) return lastId === log.lastId ? log : { lines: log.lines, lastId };
  const lines = [...log.lines, ...fresh].sort((a, b) => a.id - b.id);
  return { lines, lastId };
}

/** The lead of a saved rule's line (change.rs SAVED_LEAD). */
export const SAVED_LEAD = "Saved for this plan: ";

/** The short label shown before a line, by its kind and state. */
export function lineLabel(line: Pick<JudgeLine, "kind" | "state" | "step">): string {
  const step = line.step ? `Step ${line.step}` : "";
  const withStep = (what: string) => (step ? `${step} ${what}` : what.charAt(0).toUpperCase() + what.slice(1));
  switch (line.kind) {
    case "step_started":
      return withStep("started");
    case "step_done":
      return withStep("done");
    case "blocked":
      return line.state === "settled" ? withStep("unblocked by the judge") : withStep("blocked");
    case "asked":
      return line.state === "answered" ? "Judge answered" : withStep("asked the judge");
    case "told":
      if (line.state === "replied") return step ? `${step} replied` : "Step replied";
      if (line.state === "which") return "Which step?";
      return step ? `Told ${step.toLowerCase()}` : "Told the step";
    case "rule_saved":
      return line.state === "passed_on" ? "Rule passed on" : "Saved for this plan";
    case "change":
      return CHANGE_LABELS[line.state] ?? "Plan change";
    case "question":
      return line.state === "answered" ? "Question answered" : "Question for you";
    case "chat":
      return line.state === "owner" ? "You" : "Judge";
    default:
      return String(line.kind).replace(/_/g, " ");
  }
}

const CHANGE_LABELS: Record<string, string> = {
  proposed: "Plan change proposed",
  confirmed: "Plan change made",
  declined: "Plan change declined",
  settled: "Plan change settled",
  superseded: "Plan change replaced",
};

/** The icon group of a line (the component maps it to an icon). */
export type LineTone = "start" | "done" | "blocked" | "ask" | "told" | "rule" | "change" | "question" | "chat";

export function lineTone(line: Pick<JudgeLine, "kind">): LineTone {
  const tones: Record<JudgeLine["kind"], LineTone> = {
    step_started: "start",
    step_done: "done",
    blocked: "blocked",
    asked: "ask",
    told: "told",
    rule_saved: "rule",
    change: "change",
    question: "question",
    chat: "chat",
  };
  return tones[line.kind] ?? "change";
}

/** The text shown for a line: a saved rule always reads "Saved for this plan: <the rule>". */
export function lineText(line: Pick<JudgeLine, "kind" | "state" | "text">): string {
  const text = line.text.trim();
  if (line.kind === "rule_saved" && line.state === "saved" && !text.startsWith(SAVED_LEAD.trim()))
    return SAVED_LEAD + text;
  return text;
}

/** A question line whose card is shown inline: open, with its Inbox item still open. */
export function openQuestion(line: JudgeLine, openItems: ReadonlySet<string>): boolean {
  return line.kind === "question" && line.state === "open" && !!line.itemId && openItems.has(line.itemId);
}
