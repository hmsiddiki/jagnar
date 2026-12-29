/**
 * Runner v2's cards in the Inbox (PLAN-RUNNER-V2 step 29b): a blocker's item and a plan change's item carry a form of
 * their own (`type` "blocker" or "plan_change", made by plan/v2/blockers.rs and plan/v2/change.rs). They are answered
 * through the master's `plan_run_v2_answer`, so the answer acts on the run; a plain `inbox_answer` is refused for them.
 * A blocker's typed words and "do it here" go to its chat (`plan_run_v2_chat`, step 29c), which works as the step's
 * next attempt on the project's run handle.
 */
import type { InboxItem } from "$lib/stores/inbox.svelte";

export interface V2BlockerForm {
  type: "blocker";
  blockerId: number;
  kind: string;
  /** The offered answers, in order (the index is what `choose` sends). */
  answers: string[];
  /** The resolution card waiting for the owner's confirm, if any. */
  card: string;
  /** A secret's name: typed on the computer only, straight to the credential store. */
  secret: string;
}

export interface V2ChangeForm {
  type: "plan_change";
  changeId: number;
  card: string;
}

export type V2Form = V2BlockerForm | V2ChangeForm;

/** What the owner did with a card. */
export type V2Act = "choose" | "confirm" | "reply" | "secret" | "leave" | "say";

/** What the master answered. */
export interface V2Reply {
  kind: "card" | "ask" | "declined" | "resolved" | "do_here" | "talk" | "saved" | "applied" | "left" | "started";
  text: string;
}

const str = (v: unknown) => (typeof v === "string" ? v : "");

/** The item's v2 form, or null for any other item. */
export function v2Form(item: Pick<InboxItem, "form" | "key">): V2Form | null {
  const f = item.form as unknown as Record<string, unknown> | null | undefined;
  if (!f || typeof f !== "object") return null;
  if (f.type === "blocker" && typeof f.blocker_id === "number") {
    return {
      type: "blocker",
      blockerId: f.blocker_id,
      kind: str(f.kind),
      answers: Array.isArray(f.answers) ? f.answers.filter((a): a is string => typeof a === "string") : [],
      card: str(f.card),
      secret: str(f.secret),
    };
  }
  if (f.type === "plan_change" && typeof f.change_id === "number") {
    return { type: "plan_change", changeId: f.change_id, card: str(f.card) };
  }
  return null;
}

/** The project the card's run belongs to (the item's source, else where its button leads). */
export function v2Project(item: Pick<InboxItem, "source" | "open">): string {
  const s = item.source as unknown as Record<string, unknown> | null | undefined;
  return str(s?.project) || str((item.open as unknown as Record<string, unknown> | null | undefined)?.projectId);
}

/** The arguments of `plan_run_v2_answer` for one act on a card. */
export function v2Args(
  projectId: string,
  form: V2Form,
  act: V2Act,
  extra: { index?: number; value?: string; words?: string } = {},
): Record<string, unknown> {
  const id = form.type === "blocker" ? { blockerId: form.blockerId } : { changeId: form.changeId };
  return { projectId, ...id, act, ...extra };
}

/** The card is settled: its item goes away by itself. */
export const v2Settled = (r: V2Reply) => ["resolved", "applied", "left", "do_here"].includes(r.kind);

/** What the owner's typed words do on a plan change: words about it. (A blocker's words go to its chat.) */
export const v2WordsAct = (form: V2Form): V2Act => (form.type === "blocker" ? "reply" : "say");

/** What the blocker's chat is asked: the owner's words, or "do it here" (with `screen` when the screen was granted). */
export interface V2ChatAsk {
  words?: string;
  doHere?: boolean;
  screen?: boolean;
}

/** The arguments of `plan_run_v2_chat` for a blocker. */
export function v2ChatArgs(projectId: string, form: V2BlockerForm, ask: V2ChatAsk): Record<string, unknown> {
  return {
    projectId,
    blockerId: form.blockerId,
    words: ask.words ?? "",
    doHere: !!ask.doHere,
    screen: !!ask.screen,
  };
}

/** An answer that granted the screen ("do_here"): the chat then does the step here, on the screen, by itself. */
export const v2ChatAfter = (r: V2Reply): V2ChatAsk | null =>
  r.kind === "do_here" ? { doHere: true, screen: true } : null;
