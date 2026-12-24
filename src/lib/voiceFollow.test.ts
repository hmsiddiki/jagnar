import { describe, expect, it } from "vitest";
import {
  chatSendQuestion,
  fromHeard,
  chatWordsGo,
  draftSaid,
  followAfterSend,
  followLine,
  followWords,
  readOff,
  spokenAnswer,
  voiceOff,
  withDraft,
  type Follow,
} from "./voiceFollow";

describe("the voice follows the chat it started (PLAN-VOICE-HANDS J)", () => {
  it("the first send goes straight and starts reading; the next one asks; the yes makes drafts", () => {
    expect(chatWordsGo(null, "main")).toBe("send");
    const f = followAfterSend(null, "main");
    expect(f).toEqual({ window: "main", read: true, voiceOf: "no" });
    expect(chatWordsGo(f, "main")).toBe("ask");
    expect(chatWordsGo({ ...f, voiceOf: "yes" }, "main")).toBe("draft");
    expect(chatWordsGo({ ...f, voiceOf: "declined" }, "main")).toBe("send");
  });

  it("another window's chat is not followed by this one", () => {
    const f: Follow = { window: "main", read: true, voiceOf: "yes" };
    expect(chatWordsGo(f, "w2")).toBe("send");
    expect(followAfterSend(f, "w2")).toEqual({ window: "w2", read: true, voiceOf: "no" });
    expect(followAfterSend(f, "main").voiceOf).toBe("yes");
  });

  it("stop reading and stop being the voice each end only their part", () => {
    const f: Follow = { window: "main", read: true, voiceOf: "yes" };
    expect(readOff(f)).toEqual({ ...f, read: false });
    expect(voiceOff(f)).toEqual({ ...f, voiceOf: "declined" });
    expect(voiceOff(readOff(f))).toBeNull();
    expect(readOff({ ...f, voiceOf: "no" })).toBeNull();
    expect(readOff(null)).toBeNull();
  });

  it("the face says which chat work it follows, and nothing when it follows none (step 32)", () => {
    expect(followWords(null)).toBe("");
    const f = followAfterSend(null, "main");
    expect(followWords(f)).toBe("Reading the chat's answers");
    expect(followWords({ ...f, voiceOf: "yes" })).toBe("I am the chat's voice");
    expect(followWords(readOff(f))).toBe("");
  });

  it("drafts add with one space and say when they are long", () => {
    expect(withDraft("", " check the ads ")).toBe("check the ads");
    expect(withDraft("check the ads ", "and the budget")).toBe("check the ads and the budget");
    expect(draftSaid("")).toMatch(/empty/);
    expect(draftSaid("short")).toMatch(/Say send/);
    expect(draftSaid("x".repeat(400))).toMatch(/read it back/);
  });

  it("answers are read without code and marks, a long one in short", () => {
    expect(spokenAnswer("**D2** is running.\n\n```js\nx()\n```\n- `91` clicks")).toBe(
      "D2 is running.\n\n (code in the chat) \n91 clicks",
    );
    const long = `${"First part. ".repeat(20)}\n\n${"Second part. ".repeat(60)}`;
    const s = spokenAnswer(long);
    expect(s.startsWith("First part.")).toBe(true);
    expect(s).not.toContain("Second part.");
    expect(s.endsWith("The full answer is in the chat.")).toBe(true);
  });

  it("tables are read as plain lines and a whole answer is read with no cut", () => {
    const t = "Fewer than half:\n\n| Start | Chats |\n|---|---:|\n| Photo | 5 |\n| Text | 12 |";
    expect(spokenAnswer(t)).toBe("Fewer than half:\n\nStart: Chats.\nPhoto: 5.\nText: 12.");
    const long = `${"First part. ".repeat(20)}\n\n${"Second part. ".repeat(60)}`;
    const all = spokenAnswer(long, Infinity);
    expect(all).toContain("Second part.");
    expect(all).not.toContain("The full answer is in the chat.");
  });

  it("the full answer after a short read is read, and a box only described is not changed (Windows log 2026-12-22)", () => {
    const f: Follow = { window: "main", read: true, voiceOf: "no" };
    expect(followLine(f, "")).toContain('the full answer or the rest, reply {"do":"read","back":1}');
    const yes = followLine({ ...f, voiceOf: "yes" }, "Full answer.");
    expect(yes).toContain('the full answer or the rest, reply {"do":"read","back":1}');
    expect(yes).toContain("only say what the box holds or describe it");
  });

  it("the models are told the mode and the box", () => {
    expect(followLine(null, "")).toBe("");
    expect(followLine({ window: "main", read: true, voiceOf: "no" }, "")).toMatch(/read_off/);
    const yes = followLine({ window: "main", read: false, voiceOf: "yes" }, "check sofa photos");
    expect(yes).toMatch(/"do":"draft"/);
    expect(yes).toMatch(/draft_send/);
    expect(yes).toContain('"check sofa photos"');
    expect(yes).not.toMatch(/read_off/);
  });
});

describe("fromHeard: words for the chat come from what the user said (Windows log 2026-12-23)", () => {
  it("passes the user's words, lightly reworded", () => {
    expect(
      fromHeard(
        "What can be done to improve the ads.",
        "I would say clear the text box and write there what I say. Tell the chat what can be done to improve the acts.",
      ),
    ).toBe(true);
    expect(fromHeard("Add a test for the cart", "tell the chat to add a test for the cart")).toBe(true);
  });
  it("holds the voice's own wording sent as the user's", () => {
    const ideas =
      "Here are a few quick ideas to improve the chat:\n1. Add a timestamp next to each message so you know when updates were sent.";
    expect(fromHeard(ideas, "Tell the chat what can be done to improve that.")).toBe(false);
    expect(fromHeard(ideas, "Send in chap. that what can be done to improve it.")).toBe(false);
  });
  it("holds a message made up from a half-heard fragment", () => {
    expect(
      fromHeard(
        "Here is the status: your ad is live and running well. Yesterday it spent 1,137 taka for 21 chats.",
        "Send in chap.",
      ),
    ).toBe(false);
    expect(fromHeard("", "send it")).toBe(false);
  });
  it("works in any script", () => {
    expect(fromHeard("বিজ্ঞাপন কেমন চলছে", "চ্যাটকে বলো বিজ্ঞাপন কেমন চলছে")).toBe(true);
  });
  it("reads the held message back as a yes/no question", () => {
    expect(chatSendQuestion("Check the ads")).toBe('I would send this to the chat: "Check the ads". Shall I send it?');
  });
});
