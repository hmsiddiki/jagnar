import { describe, expect, it } from "vitest";
import { chatCardAnswer, chatCardForm } from "./inboxCard";
import type { InboxItem } from "$lib/stores/inbox.svelte";

const item = (form: unknown) => ({ form, key: "chat-question:q1" }) as unknown as InboxItem;

const questions = [
  { question: "Which port?", header: "Port", multiSelect: false, options: [{ label: "8080" }, { label: "3000" }] },
  { question: "Which checks?", header: "Checks", multiSelect: true, options: [{ label: "Lint" }, { label: "Tests" }] },
];

describe("a chat's question card in the Inbox", () => {
  it("reads the card's questions from the item's form", () => {
    const f = chatCardForm(item({ type: "chat-question", questions, ended: true, chat: "First" }));
    expect(f).toEqual({
      questions: [
        {
          question: "Which port?",
          header: "Port",
          multiSelect: false,
          options: [
            { label: "8080", description: "" },
            { label: "3000", description: "" },
          ],
        },
        {
          question: "Which checks?",
          header: "Checks",
          multiSelect: true,
          options: [
            { label: "Lint", description: "" },
            { label: "Tests", description: "" },
          ],
        },
      ],
      ended: true,
      chat: "First",
    });
  });

  it("is no chat card for other forms or a card without questions", () => {
    expect(chatCardForm(item({ choices: [{ id: "go", label: "Go" }] }))).toBeNull();
    expect(chatCardForm(item({ type: "chat-question", questions: [] }))).toBeNull();
    expect(chatCardForm(item(null))).toBeNull();
  });

  it("sends the card's answers as the chat card does", () => {
    const answers = { "Which port?": "8080", "Which checks?": "Lint, Tests" };
    expect(chatCardAnswer(answers)).toEqual({ choice: "go", answers });
  });
});
