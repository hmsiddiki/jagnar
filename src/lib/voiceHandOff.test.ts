import { describe, expect, it } from "vitest";
import {
  handOffSay,
  jobToHand,
  paidLimited,
  stuckTakeOver,
  screenHandOff,
  sentLine,
  workerBrief,
  workerSeat,
  type WorkHave,
} from "./voiceHandOff";

const paid = { id: "claude", name: "Claude Code" };
const have = (h: Partial<WorkHave> = {}): WorkHave => ({ paid, paidLimited: false, free: true, ...h });

describe("who gets a handed-off job", () => {
  it("Automatic: the paid agent when its limit allows, else the free models", () => {
    expect(workerSeat("auto", "cloudflare", have())).toMatchObject({ kind: "paid", agentId: "claude" });
    expect(workerSeat("auto", "cloudflare", have({ paidLimited: true }))).toMatchObject({
      kind: "free",
      agentId: "jagnar",
    });
    expect(workerSeat("auto", "cloudflare", have({ paid: undefined }))).toMatchObject({ kind: "free" });
    expect(workerSeat("auto", "cloudflare", have({ paid: undefined, free: false }))).toHaveProperty("none");
    expect(workerSeat("auto", "cloudflare", have({ paidLimited: true, free: false }))).toEqual({
      none: "Claude Code is at its usage limit for now.",
    });
  });

  it("Paid only and Free only never use the other side", () => {
    expect(workerSeat("paid", "cloudflare", have({ paidLimited: true }))).toHaveProperty("none");
    expect(workerSeat("free", "claude", have())).toMatchObject({ kind: "free" });
    expect(workerSeat("free", "claude", have({ free: false }))).toHaveProperty("none");
  });

  it("Same as the voice keeps the job on the voice's side", () => {
    expect(workerSeat("same", "claude", have())).toMatchObject({ kind: "paid" });
    expect(workerSeat("same", "cloudflare", have())).toMatchObject({ kind: "free" });
    expect(workerSeat("same", "local", have())).toMatchObject({ kind: "free" });
  });

  it("a usage limit counts for an hour", () => {
    const now = 10_000_000;
    expect(paidLimited(0, now)).toBe(false);
    expect(paidLimited(now - 59 * 60_000, now)).toBe(true);
    expect(paidLimited(now - 61 * 60_000, now)).toBe(false);
  });
});

describe("screen jobs", () => {
  const toPaid = workerSeat("auto", "cloudflare", have());
  it("a screen job read by the voice's own side is handed to the paid agent when stuck", () => {
    expect(screenHandOff("local:qwen2.5vl", toPaid)).toBe(true);
    expect(screenHandOff("online:nvidia/x", toPaid)).toBe(true);
    // The automatic reader (mostly Gemini Flash-Lite).
    expect(screenHandOff("", toPaid)).toBe(true);
  });
  it("read by the paid agent already, or with no paid worker, it is not handed over", () => {
    expect(screenHandOff("claude:sonnet", toPaid)).toBe(false);
    expect(screenHandOff("claude:haiku", toPaid)).toBe(false);
    expect(screenHandOff("local:x", workerSeat("free", "cloudflare", have()))).toBe(false);
    expect(screenHandOff("local:x", { none: "no" })).toBe(false);
  });
});

describe("what the worker gets", () => {
  it("the whole job, why, the talk, what was tried and the screen as text", () => {
    const b = workerBrief({
      job: "fix the failing test in project X",
      why: "code",
      talk: [{ user: "the tests fail", said: "Which project?" }],
      windows: [{ title: "Terminal", app: "Terminal" }],
      story: ["1. click 3 -> FAILED: gone"],
    });
    expect(b).toContain("fix the failing test in project X");
    expect(b).toContain("needs code written or changed");
    expect(b).toContain("User: the tests fail");
    expect(b).toContain("1. click 3 -> FAILED: gone");
    expect(b).toContain("- Terminal (Terminal)");
    expect(b).toContain("read aloud");
  });

  it("leaves out what is empty", () => {
    const b = workerBrief({ job: "make a plan", why: "plan", talk: [], windows: [] });
    expect(b).not.toContain("The talk before it");
    expect(b).not.toContain("Open windows");
  });

  it("says and logs where it went", () => {
    const seat = { kind: "paid" as const, agentId: "claude", name: "Claude Code" };
    expect(sentLine(seat, "code")).toBe("sent to Claude Code (code)");
    expect(handOffSay("no_progress", seat)).toContain("not going well on the screen");
    expect(handOffSay("plan", { kind: "free", agentId: "jagnar", name: "the free models" })).toContain(
      "the free models",
    );
  });
});

describe("the job handed over", () => {
  it("a thin job from the talker becomes the user's own words", () => {
    expect(jobToHand("code", "fix the failing test in this project")).toBe("fix the failing test in this project");
    expect(jobToHand("fix it", "fix the failing test")).toBe("fix the failing test");
    expect(jobToHand("fix the failing test in vh-proj", "fix the failing test")).toBe(
      "fix the failing test in vh-proj",
    );
    expect(jobToHand("code", "")).toBe("code");
  });
});

describe("stuckTakeOver", () => {
  it("keeps the goal and carries the steps already done", () => {
    expect(stuckTakeOver("send the list", "no_progress", ["1. opened mail", " ", "2. clicked Compose"])).toEqual({
      goal: "send the list",
      carry: {
        why: "on the screen, three looks showed no progress",
        story: ["1. opened mail", "2. clicked Compose"],
      },
    });
  });
  it("carries nothing when nothing was done", () => {
    expect(stuckTakeOver("send the list", "long", [])).toEqual({ goal: "send the list" });
    expect(stuckTakeOver("send the list", "long", undefined)).toEqual({ goal: "send the list" });
  });
});
