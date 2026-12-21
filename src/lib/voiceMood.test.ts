import { describe, expect, it } from "vitest";
import { awayText, CARE, moodLine, personalityLines } from "./voiceMood";

const DAY = 24 * 3600_000;

describe("voice personality (M1)", () => {
  it("is warm by default and answers feelings in kind", () => {
    const l = personalityLines(undefined, "", null);
    expect(l).toContain("warm friend");
    expect(l).toContain("missed you, say you missed them too");
    expect(l).toContain("never pretend to be a person");
  });

  it("calm is short and kind; plain adds only the care rule", () => {
    expect(personalityLines("calm", "", null)).toContain("calm, friendly colleague");
    expect(personalityLines("plain", "Neel", 5 * DAY)).toBe(`${CARE}\n`);
  });

  it("the care rule is there with every personality", () => {
    for (const p of ["warm", "calm", "plain", undefined]) expect(personalityLines(p, "", null)).toContain(CARE);
    expect(CARE).toContain("never contact anyone by yourself");
  });

  it("puts a heard mood to the model lightly, and nothing when unsure", () => {
    expect(moodLine("happy")).toContain("sounded just now (from its sound, not their words): happy.");
    expect(moodLine("low")).toContain("maybe tired (not sure)");
    expect(moodLine("sad")).toContain("At most once in a talk");
    // Owner 2026-12-21: sworn at, the voice said "your voice sounds super happy, so I'm rolling with that".
    expect(moodLine("happy")).toContain("never say how their voice sounds");
    expect(moodLine("happy")).toContain("angry, rude or upset words mean they are not happy");
    expect(moodLine("sad")).toContain("their words always win");
    for (const none of [null, undefined, "", "neutral", 3]) expect(moodLine(none)).toBe("");
  });

  it("uses the name the user picked, now and then", () => {
    expect(personalityLines("warm", " boss ", null)).toContain("The user likes to be called: boss.");
    expect(personalityLines("warm", "", null)).not.toContain("likes to be called");
  });

  it("welcomes them back after a day or more away", () => {
    expect(awayText(null)).toBeNull();
    expect(awayText(5 * 3600_000)).toBeNull();
    expect(awayText(DAY)).toBe("about a day");
    expect(awayText(3 * DAY)).toBe("about 3 days");
    expect(awayText(20 * DAY)).toBe("about 3 weeks");
    expect(personalityLines("warm", "", 3 * DAY)).toContain(
      "first talk with them in about 3 days: welcome them back warmly",
    );
    expect(personalityLines("calm", "", 3 * DAY)).toContain("a short welcome back");
    expect(personalityLines("warm", "", 2 * 3600_000)).not.toContain("welcome");
  });
});
