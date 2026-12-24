import { describe, expect, it } from "vitest";
import { isRisky, questionWords, spokenAsk } from "./voiceAsks";

const act = (why: string, say = "Save the access grant?") => ({
  session: "s1",
  title: "Facebook ads",
  rid: "r1",
  tool: "mcp__jagnar__screen_act",
  input: { acts: [{ act: "click", part: 4, why, say }] },
});

describe("a chat's ask read aloud", () => {
  it("says the chat's own question and asks twice for access, once for a send", () => {
    const a = spokenAsk(act("access"));
    expect(a.text).toContain('"Facebook ads"');
    expect(a.text).toContain("Save the access grant?");
    expect(a.risky).toBe(true);
    expect(isRisky(act("send"))).toBe(false);
    expect(isRisky(act("post"))).toBe(false);
    expect(isRisky({ tool: "mcp__jagnar__app_close", input: { app: "Mail" } })).toBe(true);
    expect(isRisky({ tool: "Bash", input: { command: "ls" } })).toBe(false);
  });

  it("reads a question card's first question with its choices", () => {
    const a = spokenAsk({
      session: "s1",
      title: "",
      rid: "q1",
      tool: "AskUserQuestion",
      input: {
        questions: [
          {
            question: "Which colour?",
            header: "Colour",
            multiSelect: false,
            options: [{ label: "Green" }, { label: "Blue" }],
          },
          {
            question: "Publish now?",
            header: "When",
            multiSelect: false,
            options: [{ label: "Yes" }, { label: "Later" }],
          },
        ],
      },
    });
    expect(a.questions).toHaveLength(2);
    expect(a.text).toContain("A chat asks you. It has 2 questions.");
    expect(a.text).toContain("Which colour? The choices: Green, Blue.");
    expect(questionWords(a.questions[1])).toBe("Publish now? The choices: Yes, Later.");
  });
});
