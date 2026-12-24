/**
 * A chat's ask read aloud while the voice is on (owner 2026-12-21): a permission or a question card of any chat of
 * This PC is said with the chat's name, and the spoken answer goes back to that chat. Asks the chat would ask every
 * time (access, sign-ups, a saved card, quitting an app, grave presses, keeping a sign-in) need a second spoken yes;
 * a send, post or delete and other tools need one.
 */
import { questionsOf, shortToolName, toolSummary, type Question } from "$lib/agent/events";
import type { Ask } from "./chatFront";

const SCREEN_ACT = "mcp__jagnar__screen_act";
/** Screen-act kinds asked once per chat: one spoken yes is enough. */
const ONCE = new Set(["send", "post", "delete"]);
/** Tools asked every time. */
const ALWAYS = new Set(["mcp__jagnar__app_close", "mcp__jagnar__sign_in_save"]);

export interface Spoken {
  /** The words said first. */
  text: string;
  /** A second "are you sure" before a yes counts. */
  risky: boolean;
  /** A question card: its questions, asked one by one. */
  questions: Question[];
}

function acts(input: Record<string, unknown>): Record<string, unknown>[] {
  return Array.isArray(input.acts) ? (input.acts as Record<string, unknown>[]) : [];
}

/** Whether a yes to this ask is asked again. */
export function isRisky(ask: Pick<Ask, "tool" | "input">): boolean {
  if (ALWAYS.has(ask.tool)) return true;
  if (ask.tool !== SCREEN_ACT) return false;
  const whys = acts(ask.input)
    .map((a) =>
      String(a.why ?? "")
        .trim()
        .toLowerCase(),
    )
    .filter(Boolean);
  return whys.some((w) => !ONCE.has(w));
}

/** The chat's own question on a screen act (its "say"), else a short line of what the tool does. */
function what(ask: Pick<Ask, "tool" | "input">): string {
  if (ask.tool === SCREEN_ACT) {
    const say = String(ask.input.say ?? "") || String(acts(ask.input).find((a) => a.say)?.say ?? "");
    if (say.trim()) return say.trim();
  }
  const summary = toolSummary(ask.tool, ask.input as never);
  return `it asks to use ${shortToolName(ask.tool)}${summary ? `: ${summary}` : ""}. Shall I allow it?`;
}

/** The words for one question of a card: the question and its options. */
export function questionWords(q: Question): string {
  const opts = q.options.map((o) => o.label).filter(Boolean);
  return opts.length ? `${q.question} The choices: ${opts.join(", ")}.` : q.question;
}

/** What is said for an ask. */
export function spokenAsk(ask: Ask): Spoken {
  const name = ask.title.trim() ? `The chat "${ask.title.trim()}"` : "A chat";
  const questions = ask.tool === "AskUserQuestion" ? questionsOf(ask.input) : [];
  if (questions.length) {
    const many = questions.length > 1 ? ` It has ${questions.length} questions.` : "";
    return { text: `${name} asks you.${many} ${questionWords(questions[0])}`, risky: false, questions };
  }
  return { text: `${name} waits for you: ${what(ask)}`, risky: isRisky(ask), questions: [] };
}

/** The second question before a risky yes counts. */
export function sureWords(ask: Ask): string {
  return `Are you sure? This one is asked every time because a wrong yes can do harm: ${what(ask)}`;
}
