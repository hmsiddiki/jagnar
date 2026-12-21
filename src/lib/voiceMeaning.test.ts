import { describe, expect, it } from "vitest";
import { meaningChoices, replyForPick, saysOfAction, sureEnough } from "./voiceMeaning";

describe("S5: deciding simple things on this computer", () => {
  it("turns the app's action lines into ways of saying them", () => {
    expect(
      saysOfAction("settings:voice: open Settings at Voice (this assistant: wake word, voice, microphone)"),
    ).toEqual({
      id: "app:settings:voice",
      says: ["open Settings at Voice", "open Voice settings"],
    });
    expect(saysOfAction('project:abc: open the project "Shop"')?.says).toContain("switch to the project Shop");
    expect(saysOfAction('machine:m1: show the machine "Laptop" (shown now)')?.says).toEqual([
      'show the machine "Laptop"',
      "switch to Laptop",
    ]);
    expect(saysOfAction("no colon here")).toBeNull();
  });

  it("offers go on only after being cut off, and always keeps other talk as a choice that never wins", () => {
    const lines = "settings: open Settings\nview:inbox: show the Inbox";
    expect(meaningChoices(lines, false).map((c) => c.id)).toEqual([
      "end",
      "call",
      "read",
      "read_on",
      "read_off",
      "time",
      "app:settings",
      "app:view:inbox",
      "none",
    ]);
    expect(meaningChoices(lines, true).map((c) => c.id)).toContain("go_on");
    expect(sureEnough("none", 0.99, 0.5)).toBe(false);
  });

  it("baseline: things with consequences need a clearer win than opening a view", () => {
    expect(sureEnough("app:view:inbox", 0.9, 0.86)).toBe(true);
    expect(sureEnough("app:run:stop", 0.9, 0.86)).toBe(false);
    expect(sureEnough("app:run:stop", 1.0, 0.93)).toBe(true);
    expect(sureEnough("app:machine:m1", 0.965, 0.933)).toBe(false);
  });

  it("answers a sure pick the same way a model reply is carried out", () => {
    const now = new Date(2026, 11, 2, 9, 5);
    expect(replyForPick("end", "de", now)).toEqual({ do: "end", say: "Okay." });
    expect(replyForPick("app:settings:voice", "xx", now)).toEqual({ do: "app", action: "settings:voice", say: "OK." });
    expect(replyForPick("read", "en", now)).toEqual({ do: "read", back: 1 });
    expect(replyForPick("time", "en", now)).toEqual({ do: "answer", say: "9:05 AM" });
    expect(replyForPick("go_on", "en", now)).toEqual({ do: "go_on" });
    // Its name alone, also mid-reply, is a call: it says "Yes?" and listens, the talk goes on.
    expect(replyForPick("call", "en", now)).toEqual({ do: "answer", say: "Yes?" });
    expect(replyForPick("call", "de", now)).toEqual({ do: "answer", say: "Ja?" });
    expect(replyForPick("call", "xx", now)).toEqual({ do: "answer", say: "Yes?" });
    expect(replyForPick("whatever", "en", now)).toBeNull();
  });
});
