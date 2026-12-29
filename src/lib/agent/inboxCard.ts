// A chat's question card that waited long (or whose agent ended) is an Inbox item whose form carries the card's
// questions (PLAN-JUDGE-CHAT 4): the Inbox shows the same card, and its answers go to the chat's agent as the chat
// card's do.
import { questionsOf, type Question } from "./events";
import type { InboxAnswer, InboxItem } from "$lib/stores/inbox.svelte";

export interface ChatCardForm {
  questions: Question[];
  /** Its agent ended: answering starts it again in that chat. */
  ended: boolean;
  /** The chat's title. */
  chat: string;
}

/** The chat card in an Inbox item's form; null for any other item. */
export function chatCardForm(item: Pick<InboxItem, "form">): ChatCardForm | null {
  const f = item.form;
  if (!f || f.type !== "chat-question") return null;
  const questions = questionsOf({ questions: f.questions });
  if (!questions.length) return null;
  return { questions, ended: f.ended === true, chat: typeof f.chat === "string" ? f.chat : "" };
}

/** The Inbox answer for the card's answers (question text -> answer), as the chat card sends them. */
export function chatCardAnswer(answers: Record<string, string>): InboxAnswer {
  return { choice: "go", answers };
}
