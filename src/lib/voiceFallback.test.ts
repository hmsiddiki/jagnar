import { describe, expect, it, vi } from "vitest";
import { Fallbacks, SAY_AGAIN_MS, SKIP_MS, failWords, fellBackSay, talkChain, withTimeout } from "./voiceFallback";

const all = { nemotron: true, free: true, local: true, claude: true };

describe("the fallback order", () => {
  it("Nemotron free, the free models, this computer's model, then the paid agent", () => {
    expect(talkChain("nemotron", all)).toEqual(["nemotron", "free", "local", "claude"]);
    expect(talkChain("claude", all)).toEqual(["claude", "nemotron", "free", "local"]);
  });

  it("leaves out what is not set up, but always tries the chosen one", () => {
    expect(talkChain("nemotron", { ...all, nemotron: false, local: false })).toEqual(["nemotron", "free", "claude"]);
  });

  it("says why in plain words", () => {
    expect(failWords("NVIDIA NIM: 429 Too Many Requests")).toBe("its free limit is used up for now");
    expect(failWords("401 Unauthorized")).toBe("its key was refused");
    expect(failWords("too slow")).toBe("it is too slow right now");
    expect(failWords("error sending request: dns error")).toBe("it cannot be reached");
    expect(fellBackSay("nemotron", "claude", "429")).toBe(
      "Nemotron free is not answering, its free limit is used up for now, so I am using Claude Code for now.",
    );
  });
});

describe("said once, skipped for a while", () => {
  it("a switch is said once until the talker answers again", () => {
    const f = new Fallbacks();
    expect(f.sayOnce("nemotron", "free")).toBe(true);
    expect(f.sayOnce("nemotron", "free")).toBe(false);
    f.failed("nemotron");
    f.answered("nemotron");
    expect(f.sayOnce("nemotron", "free")).toBe(true);
  });

  it("failing again after a long while is said again", () => {
    const f = new Fallbacks();
    f.failed("nemotron", 0);
    expect(f.sayOnce("nemotron", "free")).toBe(true);
    f.failed("nemotron", 60_000);
    expect(f.sayOnce("nemotron", "free")).toBe(false);
    f.failed("nemotron", 60_000 + SAY_AGAIN_MS);
    expect(f.sayOnce("nemotron", "free")).toBe(true);
  });

  it("a failed talker is skipped for a few minutes", () => {
    const f = new Fallbacks();
    f.failed("nemotron", 1000);
    expect(f.skipped("nemotron", 1000 + SKIP_MS - 1)).toBe(true);
    expect(f.skipped("nemotron", 1000 + SKIP_MS)).toBe(false);
    expect(f.skipped("free", 1000)).toBe(false);
  });

  it("a slow answer counts as a failure", async () => {
    vi.useFakeTimers();
    const slow = withTimeout(new Promise<string>(() => {}), 100);
    vi.advanceTimersByTime(101);
    await expect(slow).rejects.toThrow("too slow");
    vi.useRealTimers();
    await expect(withTimeout(Promise.resolve("ok"), 100)).resolves.toBe("ok");
  });

  // Owner 2026-12-21: Nemotron kept failing on Windows and the log only said Claude Code answered; a new key waited
  // out the skip before it was tried.
  it("keeps why a talker failed and tries every talker again once a key is saved", () => {
    const f = new Fallbacks();
    f.failed("nemotron", 1000, "HTTP 403 Authorization failed");
    expect(f.skipped("nemotron", 2000)).toBe(true);
    expect(f.why("nemotron")).toBe("HTTP 403 Authorization failed");
    f.retryAll();
    expect(f.skipped("nemotron", 2000)).toBe(false);
    expect(f.why("nemotron")).toBe("HTTP 403 Authorization failed");
  });
});
