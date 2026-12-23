import { describe, expect, it } from "vitest";
import {
  BUILT_IN_ROLES,
  automaticWords,
  gradeWord,
  paidModelChoices,
  reviewOffWarning,
  voiceRolesOf,
} from "./paidVoice";
import { CLAUDE_CODE, JAGNAR_AGENT, paidAgents, type AgentModel } from "./providers";

const m = (id: string, out: number, extra: Partial<AgentModel> = {}): AgentModel => ({
  id,
  label: id,
  price: [out / 5, out],
  ...extra,
});

describe("paid models for the voice", () => {
  it("Claude Code: Haiku talks, Opus (not Fable) reviews, from the built-in table", () => {
    expect(CLAUDE_CODE.paid).toBe(true);
    expect(CLAUDE_CODE.voiceRoles).toEqual({ talker: "claude-haiku-5-5", reviewer: "claude-opus-5-6" });
  });

  it("only paid agents are listed; Jagnar's own agent is not one", () => {
    expect(paidAgents()).toContain(CLAUDE_CODE);
    expect(paidAgents()).not.toContain(JAGNAR_AGENT);
  });

  it("an agent with no models offers nothing", () => {
    expect(voiceRolesOf("codex", [])).toBeUndefined();
    expect(voiceRolesOf("codex", [m("x", 1, { status: "retired" })])).toBeUndefined();
  });

  it("an agent without a row: the cheapest talks, the strongest (listed first) reviews", () => {
    const models = [m("big-pro", 40), m("mid", 10), m("small-mini", 2)];
    expect(voiceRolesOf("codex", models, [])).toEqual({ talker: "small-mini", reviewer: "big-pro" });
  });

  it("a release row comes before the built-in one, by id or family word", () => {
    const models = [
      m("claude-fable-5-2", 40),
      m("claude-opus-5-6", 20),
      m("claude-sonnet-5-6", 10),
      m("claude-haiku-5-5", 0.5),
    ];
    expect(voiceRolesOf("claude-code", models, [])).toEqual({
      talker: "claude-haiku-5-5",
      reviewer: "claude-opus-5-6",
    });
    const release = [{ agent: "claude-code", talker: "sonnet", reviewer: "claude-fable-5-2" }];
    expect(voiceRolesOf("claude-code", models, release)).toEqual({
      talker: "claude-sonnet-5-6",
      reviewer: "claude-fable-5-2",
    });
    // A row naming a model the agent no longer offers falls back, it never names a missing model.
    expect(voiceRolesOf("claude-code", models, [{ agent: "claude-code", talker: "gone", reviewer: "gone" }])).toEqual({
      talker: "claude-haiku-5-5",
      reviewer: "claude-fable-5-2",
    });
    expect(BUILT_IN_ROLES.find((r) => r.agent === "claude-code")?.reviewer).toBe("opus");
  });

  it("every choice says paid, cheapest first, retired left out", () => {
    const c = paidModelChoices([m("a", 20), m("b", 0.5), m("c", 5, { status: "retired" }), { id: "d", label: "d" }]);
    expect(c.map((x) => x.id)).toEqual(["b", "a", "d"]);
    expect(c.every((x) => x.label.includes("paid"))).toBe(true);
    expect(c[2].label).toBe("d · paid");
  });

  it("Settings, Voice, Paid: each row says paid, its price and its grade; Automatic says which model it means", () => {
    const models = [m("claude-opus-5-6", 25), m("claude-haiku-5-5", 5)];
    const grade = (id: string) => (id.includes("haiku") ? "light" : "strong") as "light" | "strong";
    const c = paidModelChoices(models, grade);
    expect(c[0]).toEqual({ id: "claude-haiku-5-5", label: "claude-haiku-5-5 · paid, $1 / $5 per M · light, reviewed" });
    expect(c[1].label).toBe("claude-opus-5-6 · paid, $5 / $25 per M · strong");
    expect(automaticWords("claude-opus-5-6", models, grade)).toBe(
      "Automatic: claude-opus-5-6 · paid, $5 / $25 per M · strong",
    );
    expect(automaticWords("", models, grade)).toBe("Automatic");
    expect(automaticWords("gone-1", models, grade)).toBe("Automatic: gone-1 · paid");
    expect(gradeWord("unknown")).toBe("");
  });

  it("review off warns for a light or ungraded talker only", () => {
    expect(reviewOffWarning(true, "Haiku 5.5", "light")).toContain("Haiku 5.5 is a light model");
    expect(reviewOffWarning(true, "X", "unknown")).toContain("not graded yet");
    expect(reviewOffWarning(true, "Opus 5.6", "strong")).toBe("");
    expect(reviewOffWarning(false, "Haiku 5.5", "light")).toBe("");
  });
});
