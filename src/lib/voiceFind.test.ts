import { describe, expect, it } from "vitest";
import {
  choiceLabels,
  findKey,
  findQuestion,
  findResultOf,
  foundLine,
  knownForVoice,
  pickedItem,
  withFoundName,
  FOUND_NAMES_KEPT,
  type FoundItem,
} from "./voiceFind";

const jagnar: FoundItem = { kind: "project", id: "p1", name: "Jagnar", detail: "/p/jagnar" };
const mobile: FoundItem = { kind: "project", id: "p2", name: "Jagnar mobile" };
const jagner: FoundItem = { kind: "project", id: "p5", name: "Jagner" };

describe("finding things by name (PLAN-VOICE-HANDS 23)", () => {
  it("keeps the heard form the way the core does", () => {
    expect(findKey("The Jagnar project!")).toBe("jagnar");
    expect(findKey("voice hands plan")).toBe("voice hands");
    expect(findKey("the project")).toBe("the project");
  });

  it("asks with the choices named, the kind added when two share a name", () => {
    expect(findQuestion(choiceLabels([jagnar, mobile]))).toBe("Jagnar or Jagnar mobile?");
    expect(findQuestion(["A", "B", "C"])).toBe("A, B or C?");
    const note: FoundItem = { kind: "note", id: "n1", name: "Jagnar" };
    expect(choiceLabels([jagnar, note])).toEqual(["the project Jagnar", "the note Jagnar"]);
  });

  it("reads the answer to the question: the choice itself or its own words, else unclear", () => {
    const labels = choiceLabels([jagnar, mobile]);
    expect(pickedItem("Jagnar mobile", labels, [jagnar, mobile])).toBe(mobile);
    expect(pickedItem("jagnar", labels, [jagnar, mobile])).toBe(jagnar);
    expect(pickedItem("the mobile one", labels, [jagnar, mobile])).toBe(mobile);
    expect(pickedItem("just jagnar please", labels, [jagnar, mobile])).toBe(jagnar);
    expect(pickedItem("the other one", labels, [jagnar, mobile])).toBeNull();
    expect(pickedItem("jagner", choiceLabels([jagnar, jagner]), [jagnar, jagner])).toBe(jagner);
  });

  it("reads the core's answer with care", () => {
    expect(findResultOf(null, "Jagnar").result).toBe("none");
    expect(findResultOf({ result: "found", items: [{ kind: "thing", id: "x", name: "y" }] }, "y").result).toBe("none");
    const r = findResultOf({ result: "ask", items: [jagnar, jagner], key: "jagnar", learned: false, gone: true }, "x");
    expect(r).toMatchObject({ result: "ask", key: "jagnar", gone: true });
  });

  it("learns answers newest first, one per heard form, capped", () => {
    let list = withFoundName([], { heard: "jagnar", kind: "project", id: "p1", name: "Jagnar" });
    list = withFoundName(list, { heard: "The Jagnar", kind: "project", id: "p5", name: "Jagner" });
    expect(list).toHaveLength(1);
    expect(list[0].id).toBe("p5");
    for (let i = 0; i < 40; i++) list = withFoundName(list, { heard: `n${i}`, kind: "note", id: `${i}`, name: "x" });
    expect(list).toHaveLength(FOUND_NAMES_KEPT);
    expect(list[0].heard).toBe("n39");
  });

  it("gives what was found in the talk as short lines, not the one found just now twice", () => {
    expect(foundLine(jagnar)).toBe("project Jagnar (/p/jagnar)");
    expect(knownForVoice([], "")).toBe("");
    const k = knownForVoice([jagnar, mobile], foundLine(jagnar));
    expect(k).toContain("- project Jagnar mobile");
    expect(k).not.toContain("/p/jagnar");
  });
});

describe("names said without a lookup (PLAN-VOICE-HANDS 27)", () => {
  it("a named item neither known nor found just now is missed; anything else is not", async () => {
    const { unlookedOf } = await import("./voiceFind");
    const j = { kind: "project" as const, id: "p1", name: "Jagnar" };
    const bank = { kind: "reminder" as const, id: "r1", name: "Call the bank" };
    expect(unlookedOf([j], [], "")).toContain("the user named Jagnar (project)");
    expect(unlookedOf([j, bank], [], "")).toContain("Jagnar (project), Call the bank (reminder)");
    expect(unlookedOf([j], [j], "")).toBe("");
    expect(unlookedOf([j], [], "project Jagnar (/p/jagnar)")).toBe("");
    expect(unlookedOf([], [], "")).toBe("");
    expect(unlookedOf(null, [], "")).toBe("");
    expect(unlookedOf([{ id: 3 }, "x"], [], "")).toBe("");
  });
});
