import { describe, expect, it } from "vitest";
import {
  loggedSaid,
  parseReply,
  recallLines,
  LEARN_SYSTEM,
  VOICE_SYSTEM,
  learnSystem,
  misheardForVoice,
  misheardSummary,
  MISHEARD_LINES,
  MISHEARD_FORMS,
} from "./voice.svelte";

describe("the voice's log", () => {
  it("keeps what each reply did in a few words", () => {
    expect(loggedSaid({ do: "answer", say: "It is noon." })).toBe("It is noon.");
    expect(loggedSaid({ do: "screen", goal: "open PageSpeed in Vivaldi", say: "On it" })).toBe(
      "screen job: open PageSpeed in Vivaldi",
    );
    expect(loggedSaid({ do: "pc", act: "open_app", target: "Spotify", say: "ok" })).toBe("open_app Spotify");
    expect(loggedSaid({ do: "picture", prompt: "a red fox" })).toBe("picture: a red fox");
    expect(loggedSaid({ do: "ignore" })).toBe("");
  });

  it("reads a look back at earlier talks", () => {
    expect(parseReply('{"do":"recall","query":"vivaldi"}')).toEqual({ do: "recall", query: "vivaldi" });
    expect(parseReply('{"do":"recall"}')).toEqual({ do: "recall", query: "" });
    expect(VOICE_SYSTEM).toContain('"do":"recall"');
    expect(VOICE_SYSTEM).toContain("About the user");
  });

  it("gives earlier talks to the model as lines", () => {
    const lines = recallLines([
      { t: 1764806400, heard: "open page speed", listener: "simple", route: "screen", said: "screen job: x" },
      { t: 1764806460, heard: "", listener: "", route: "job done", said: "x, 3 steps" },
    ]);
    expect(lines).toContain('the user said "open page speed"; you: screen, screen job: x');
    expect(lines.split("\n")[1]).toContain("job done: x, 3 steps");
  });

  it("learns lasting things about the user only, never secrets or other people", () => {
    expect(LEARN_SYSTEM).toContain('{"learned":[');
    expect(LEARN_SYSTEM).toMatch(/never one-off requests, passwords/);
    expect(LEARN_SYSTEM).toContain("never anything about other people");
  });
  it("looks for misheard words only when the user turned that on", () => {
    expect(LEARN_SYSTEM).toContain("Note nothing about how the user speaks");
    expect(LEARN_SYSTEM).not.toContain('"misheard":[');
    const on = learnSystem(true);
    expect(on).toContain('"misheard":[{"heard"');
    expect(on).toContain("never guesses");
    expect(on).toContain("never anything about other people");
  });

  it("tells the voice the misheard words only while the option is on", () => {
    const misheard = [{ heard: "pay speed", meant: "PageSpeed" }];
    expect(misheardForVoice({ learn_misheard: false, misheard })).toBe("");
    expect(misheardForVoice({ learn_misheard: true, misheard: [] })).toBe("");
    expect(misheardForVoice(undefined)).toBe("");
    const line = misheardForVoice({ learn_misheard: true, misheard });
    expect(line).toContain('"PageSpeed": "pay speed"');
    expect(line).toContain("they may mean the written words");
  });

  it("folds the misheard pairs into a short summary: one line per meaning, newest first, a fixed size", () => {
    const list = [
      { heard: "pay speed", meant: "PageSpeed" },
      { heard: "dakha post", meant: "Dhaka Post" },
      { heard: "page speak", meant: "pagespeed" },
      { heard: "Pay Speed", meant: "PageSpeed" },
    ];
    expect(misheardSummary(list).split("\n")).toEqual([
      '"PageSpeed": "Pay Speed", "page speak"',
      '"Dhaka Post": "dakha post"',
    ]);
    const many = Array.from({ length: 40 }, (_, i) => ({ heard: `w${i}`, meant: `m${i % 20}` }));
    const lines = misheardSummary(many).split("\n");
    expect(lines).toHaveLength(MISHEARD_LINES);
    expect(lines[0]).toBe('"m19": "w39", "w19"');
    const forms = Array.from({ length: 9 }, (_, i) => ({ heard: `f${i}`, meant: "Jagnar" }));
    expect(misheardSummary(forms).split(", ")).toHaveLength(MISHEARD_FORMS);
    expect(misheardSummary(undefined)).toBe("");
  });
});
