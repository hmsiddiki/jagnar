import { describe, expect, it, vi } from "vitest";
import {
  Fallbacks,
  browserSearch,
  TALKER_SHORT,
  TALKER_NAMES,
  SAY_AGAIN_MS,
  SKIP_MS,
  failWords,
  fellBackSay,
  talkChain,
  tryLine,
  withTimeout,
} from "./voiceFallback";

const all = { nemotron: true, cloudflare: true, gemini: true, free: true, local: true, claude: true };

describe("the fallback order", () => {
  it("a judge falls to the other judge first, then the talkers", () => {
    expect(talkChain("gemini", all)).toEqual(["gemini", "claude", "cloudflare", "nemotron", "free", "local"]);
    expect(talkChain("claude", all)).toEqual(["claude", "gemini", "cloudflare", "nemotron", "free", "local"]);
    expect(talkChain("nemotron", all, "judge")).toEqual([
      "nemotron",
      "gemini",
      "claude",
      "cloudflare",
      "free",
      "local",
    ]);
  });

  it("a talker falls to the other free talkers first, then the judges", () => {
    expect(talkChain("cloudflare", all, "talk")).toEqual([
      "cloudflare",
      "nemotron",
      "free",
      "local",
      "gemini",
      "claude",
    ]);
    expect(talkChain("nemotron", all, "talk")).toEqual(["nemotron", "cloudflare", "free", "local", "gemini", "claude"]);
    expect(talkChain("gemini", all, "talk")).toEqual(["gemini", "cloudflare", "nemotron", "free", "local", "claude"]);
  });

  it("leaves out what is not set up, but always tries the chosen one", () => {
    expect(talkChain("nemotron", { ...all, nemotron: false, cloudflare: false, gemini: false, local: false })).toEqual([
      "nemotron",
      "claude",
      "free",
    ]);
    expect(talkChain("cloudflare", { ...all, nemotron: false, local: false, claude: false }, "talk")).toEqual([
      "cloudflare",
      "free",
      "gemini",
    ]);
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

describe("every try in the log", () => {
  it("names the talker and its model, the time, and the error", () => {
    expect(tryLine("nemotron", "nvidia/nemotron-x", 20_000, "too slow")).toBe(
      "Nemotron free (nvidia/nemotron-x) failed after 20.0 s: too slow",
    );
    expect(tryLine("claude", "", 3_140)).toBe("Claude Code in 3.1 s");
    expect(tryLine("cloudflare", "@cf/openai/gpt-oss-20b", 2_400, undefined, 1_150)).toBe(
      "Cloudflare free (@cf/openai/gpt-oss-20b) in 2.4 s, first words after 1.1 s",
    );
  });
});

describe("said once, skipped for a while", () => {
  it("only a talker that cannot answer at all is skipped; a slow or limited one is asked again next turn", () => {
    const f = new Fallbacks();
    f.failed("nemotron", 1000, "too slow");
    expect(f.skipped("nemotron", 1001)).toBe(false);
    f.failed("nemotron", 1000, "NVIDIA NIM: 429 Too Many Requests");
    expect(f.skipped("nemotron", 1001)).toBe(false);
    f.failed("nemotron", 1000, "401: Unauthorized");
    expect(f.skipped("nemotron", 1001)).toBe(true);
    f.failed("local", 1000, "local model not set up");
    expect(f.skipped("local", 1001)).toBe(true);
  });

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

  it("a talker that cannot answer is skipped for a few minutes", () => {
    const f = new Fallbacks();
    f.failed("nemotron", 1000, "403 Forbidden");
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

describe("browserSearch", () => {
  it("asks to search in the browser, with the search address ready", () => {
    const s = browserSearch("today's top news");
    expect(s?.question).toBe("My search did not work just now. Shall I search in your browser?");
    expect(browserSearch("news", true)?.question).toBe("My web search is turned off. Shall I search in your browser?");
    expect(s?.url).toBe("https://www.google.com/search?q=today's%20top%20news");
  });
  it("has nothing to search for an empty query", () => {
    expect(browserSearch("  ")).toBeNull();
  });
});

describe("the big face's talker tag", () => {
  it("has a short name for every talker", () => {
    expect(Object.keys(TALKER_SHORT).sort()).toEqual(Object.keys(TALKER_NAMES).sort());
    expect(TALKER_SHORT.cloudflare).toBe("Cloudflare");
    expect(TALKER_SHORT.claude).toBe("Claude");
  });
});
