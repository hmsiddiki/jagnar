import { describe, expect, it } from "vitest";
import {
  chatWordsGo,
  draftSaid,
  followAfterSend,
  followLine,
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
