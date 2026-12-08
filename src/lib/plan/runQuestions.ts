/**
 * The run screen's questions (PLAN-MOBILE step 13, the window's side): the open blocker and plan change cards of one
 * project's runs, shown in a bubble over the plan view that opens to a sheet. Followed by their key, which stays when
 * the computer changes an item.
 */
import type { InboxItem } from "$lib/stores/inbox.svelte";
import { v2Form, v2Project } from "./v2Card";

export const questionKey = (i: Pick<InboxItem, "id" | "key">): string => i.key || i.id;

/** The open run questions of a project, oldest first. */
export function runQuestions(items: InboxItem[], projectId: string): InboxItem[] {
  return items
    .filter((i) => i.type === "answer" && i.status === "open" && !!v2Form(i) && v2Project(i) === projectId)
    .sort((a, b) => a.at - b.at);
}

/** The index of the question shown: the wanted key's, else the first. */
export function shownIndex(items: InboxItem[], at: string | null): number {
  const n = at === null ? -1 : items.findIndex((i) => questionKey(i) === at);
  return n >= 0 ? n : 0;
}

/** Whether a key not seen before came (the bubble pulses once), and the keys seen so far. */
export function newcomers(seen: Set<string>, items: InboxItem[]): { pulse: boolean; seen: Set<string> } {
  const keys = items.map(questionKey);
  const pulse = keys.some((k) => !seen.has(k));
  return { pulse, seen: pulse ? new Set([...seen, ...keys]) : seen };
}
