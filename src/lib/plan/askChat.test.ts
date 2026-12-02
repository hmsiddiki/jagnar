import { describe, expect, it } from "vitest";
import {
  CHAT_RULES,
  agreedNotes,
  applyReply,
  chatPrompt,
  nextOpen,
  opening,
  parseChatReply,
  questionsFromCheck,
  type AskQuestion,
} from "./askChat";

const QS: AskQuestion[] = [
  {
    id: "q1",
    text: "Where are the core notes?",
    suggestion: "the qchmmart memory folder",
    why: "steps 1-6 update them",
  },
  { id: "q2", text: "Test on a scratch copy, or on the site after a backup?", suggestion: "a scratch copy" },
  { id: "q3", text: "Open tabs in your browser?", verdict: "No, the run loads the pages itself", settledBefore: true },
];

describe("the talk that settles a run's questions", () => {
  it("baseline: a free answer like 'forget about that rule, go on' reaches the model with every question and the talk", () => {
    const p = chatPrompt(
      "Plan CORE-BUGFIX-PLAN.md, steps 1-5",
      QS,
      [{ who: "jagnar", text: "I need 2 things." }],
      "forget about that rule, go on",
    );
    expect(p).toContain("The owner says now: forget about that rule, go on");
    expect(p).toContain(
      "- q1 [OPEN] Where are the core notes? (why: steps 1-6 update them; your suggestion: the qchmmart memory folder)",
    );
    expect(p).toContain(
      "- q3 [SETTLED (before the talk): No, the run loads the pages itself] Open tabs in your browser?",
    );
    expect(p).toContain("You: I need 2 things.");
    expect(p).toContain("forget about that");
  });

  it("baseline: a verdict is written under its question and the next open one is named", () => {
    const r = parseChatReply(
      'ok {"say":"Got it.","verdicts":[{"id":"q1","verdict":"Notes: list the changes in the report"},{"id":"q9","verdict":"x"}],"add":[{"text":"Keep a backup of the site?","suggestion":"yes"}],"reopen":[]}',
      QS,
    );
    expect(r.verdicts).toEqual([{ id: "q1", verdict: "Notes: list the changes in the report" }]);
    const after = applyReply(QS, r);
    expect(after[0].verdict).toBe("Notes: list the changes in the report");
    expect(after[3]).toEqual({ id: "q4", text: "Keep a backup of the site?", suggestion: "yes" });
    expect(nextOpen(after)?.id).toBe("q2");
  });

  it("an unclear answer settles nothing; a reopened verdict is open again; plain text is said as it is", () => {
    const r = parseChatReply('{"say":"Which site do you mean?","verdicts":[],"reopen":["q3"]}', QS);
    const after = applyReply(QS, r);
    expect(after.filter((q) => q.verdict)).toHaveLength(0);
    expect(parseChatReply("Sorry, say that again?", QS)).toEqual({
      say: "Sorry, say that again?",
      verdicts: [],
      add: [],
      reopen: [],
    });
  });

  it("in the Inbox it talks as part of a run that goes on, not as the check before it", () => {
    const p = chatPrompt("A run asks this", QS.slice(0, 1), [], "use mailpit", true);
    expect(p).toContain("It stopped at the question below");
    expect(p).toContain("when none is open, say the run goes on with it.");
    expect(p).not.toContain("ready to start");
    expect(opening(QS.slice(0, 1), true)).toContain("then the run goes on with it");
  });

  it("opens with how many things it needs and the first, and says when it has everything", () => {
    expect(opening(QS)).toContain(
      "I need 2 things from you. First: Where are the core notes? I suggest: the qchmmart memory folder",
    );
    expect(opening(QS.map((q) => ({ ...q, verdict: "x" })))).toContain("I have everything I need");
  });
});

describe("the check's findings in the talk (driven with CORE-BUGFIX-PLAN.md on a scratch copy, 2026-12-02)", () => {
  const check = {
    questions: [
      {
        question: "Create a throwaway admin in the scratch database?",
        because: "admin pages",
        recommended: "Yes, remove it after",
        sort: "decide",
        fromMemory: false,
      },
      { question: "Where are the core notes?", because: "steps 1-6", recommended: "", sort: "you", fromMemory: false },
      { question: "Open tabs in your browser?", because: "", recommended: "No", sort: "you", fromMemory: true },
    ],
    setup: [
      {
        what: "Optional: add a rule for /qpfixscratch to the web server settings and reload it. " + "x".repeat(320),
        why: "pretty addresses",
      },
    ],
  };

  it("baseline: what Jagnar settles itself starts folded with its answer; what needs the owner and setup start open, in full", () => {
    const q = questionsFromCheck(check);
    expect(q.map((x) => [x.id, !!x.verdict, !!x.settledBefore])).toEqual([
      ["q1", true, true],
      ["q2", false, false],
      ["q3", true, true],
      ["q4", false, false],
    ]);
    expect(q[0].verdict).toBe("Yes, remove it after");
    expect(q[3].text).toBe(check.setup[0].what);
  });

  it("baseline: the talk's verdicts beyond the check's own questions go to every step as notes", () => {
    const q = questionsFromCheck(check).map((x) =>
      x.id === "q4" ? { ...x, verdict: "Leave the web server alone" } : x,
    );
    expect(agreedNotes(q, check.questions.length)).toEqual([
      `Agreed with the owner before the run: ${check.setup[0].what} -> Leave the web server alone`,
    ]);
  });
});

describe("the talk adds no questions the run can settle itself", () => {
  it("baseline: the rules forbid asking about addresses, logins, test setup the run can find or make (gate run 2026-12-02)", () => {
    const rules = CHAT_RULES.join(" ");
    expect(rules).toContain("Add a new question only when his answer opens a choice that only he can make.");
    expect(rules).toMatch(/Never ask what the run can find or settle itself: addresses, logins/);
    expect(rules).not.toContain("When an answer opens something new the run will need, add it as a new question.");
  });
});

describe("a held step's question in the run panel", () => {
  it("is a talk unless it asks for a login, which keeps the private box", async () => {
    const { asksForLogin } = await import("./askChat");
    expect(asksForLogin("Please send an admin username for the copy site and share its password privately")).toBe(true);
    expect(asksForLogin("Which API key should the run use?")).toBe(true);
    expect(
      asksForLogin(
        "Do you want the test copy's web server changed so its short page addresses can be fully tested, or is the check already done enough?",
      ),
    ).toBe(false);
  });
});

describe("a run's question in the talk", () => {
  it("starts with the question itself, so reading it aloud says what is asked", async () => {
    const { opening } = await import("./askChat");
    const said = opening([{ id: "q1", text: "Reload the web server as administrator?" }], true);
    expect(said.startsWith("Reload the web server as administrator? Answer here in your own words")).toBe(true);
    expect(opening([{ id: "q1", text: "x", verdict: "yes" }], true)).toBe("Answered. The run goes on with it.");
  });
});
