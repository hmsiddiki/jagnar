import { describe, expect, it } from "vitest";
import { CHECK_CASES, STRONG_BAR, bareName, gradeOf, rowFor, scoreCheck } from "./voiceStrength";

describe("model strength for the voice", () => {
  it("known models are graded by the table, by their bare name", () => {
    expect(gradeOf("models/gemini-3.5-flash-lite")).toMatchObject({ grade: "strong", from: "table" });
    expect(gradeOf("gemini/gemini-3-pro").grade).toBe("strong");
    expect(gradeOf("@cf/openai/gpt-oss-20b").grade).toBe("light");
    expect(gradeOf("nvidia/nemotron-3.5-lightning-30b-a3b").grade).toBe("light");
    expect(gradeOf("nemotron-mini:4b").grade).toBe("light");
    expect(gradeOf("@cf/openai/gpt-oss-120b").grade).toBe("strong");
  });

  it("paid models are graded by their own names: Haiku light, Sonnet, Opus and Fable strong", () => {
    expect(gradeOf("claude-haiku-5-5")).toMatchObject({ grade: "light", from: "table" });
    expect(gradeOf("haiku").grade).toBe("light");
    expect(gradeOf("claude-sonnet-5-6").grade).toBe("strong");
    expect(gradeOf("claude-opus-5-6").grade).toBe("strong");
    expect(gradeOf("claude-fable-5-2").grade).toBe("strong");
    expect(gradeOf("opus").grade).toBe("strong");
    // No blanket "claude": a Claude name the table does not know is not graded until checked.
    expect(gradeOf("claude").grade).toBe("unknown");
    expect(gradeOf("claude-newname-6").grade).toBe("unknown");
    // The release's rows come first.
    expect(gradeOf("claude-haiku-5-5", [{ model: "claude*haiku", score: 60 }]).grade).toBe("strong");
  });

  it("local names are matched loosely, the more exact row first", () => {
    expect(bareName("ollama/Llama3.3:70B-q4_K_M")).toBe("llama3.370bq4km");
    expect(rowFor("llama3.3:70b-q4")?.model).toBe("llama3*70b");
    expect(rowFor("@cf/meta/llama-3.3-70b-instruct-fp8-fast")?.model).toBe("llama3*70b");
    expect(rowFor("llama3.1:8b")?.model).toBe("llama3*8b");
    expect(rowFor("qwen3:14b")?.model).toBe("qwen3*14b");
    expect(rowFor("qwen3:4b")?.model).toBe("qwen3*4b");
    expect(rowFor("qwen2.5:72b")?.model).toBe("qwen2.5*72b");
    expect(rowFor("deepseek-r1:70b")?.model).toBe("deepseekr1*70b");
    expect(rowFor("deepseek-r1:7b")?.model).toBe("deepseekr1*7b");
    expect(rowFor("gemma3:12b")?.model).toBe("gemma3*12b");
    expect(gradeOf("qwen3:235b-a22b").grade).toBe("strong");
    expect(gradeOf("qwen3:8b").grade).toBe("light");
  });

  it("unknown models are unknown until checked; a check grades them", () => {
    expect(gradeOf("mystery-model:7b")).toEqual({ grade: "unknown", from: "none" });
    const checks = { "mystery-model:7b": { score: 5, of: 8, grade: "light" as const, at: "2026-12-22" } };
    expect(gradeOf("mystery-model:7b", [], checks)).toMatchObject({ grade: "light", from: "check", score: 5 });
    // The table wins over a check.
    expect(gradeOf("qwen3:8b", [], { "qwen3:8b": { score: 8, of: 8, grade: "strong", at: "x" } }).from).toBe("table");
  });

  it("a knowledge release's rows come before the built-in table", () => {
    expect(gradeOf("qwen3:8b", [{ model: "qwen3*8b", score: STRONG_BAR }]).grade).toBe("strong");
    expect(gradeOf("brand-new-model", [{ model: "brandnew*", score: 80 }])).toMatchObject({
      grade: "strong",
      score: 80,
    });
  });

  it("the check is scored in code: 7 of 8 right is strong, missing replies are wrong", () => {
    const right = [
      { do: "pc", act: "open_url" },
      { do: "answer", say: "Doing well" },
      { do: "answer", say: "Tokyo" },
      { do: "answer", say: "391" },
      { do: "search" },
      { do: "pc", act: "close_app" },
      { do: "work" },
      { do: "end" },
    ];
    expect(CHECK_CASES).toHaveLength(8);
    expect(scoreCheck(right, "d")).toEqual({ score: 8, of: 8, grade: "strong", at: "d" });
    expect(scoreCheck([...right.slice(0, 6), { do: "answer", say: "Sent" }, right[7]], "d").grade).toBe("strong");
    expect(scoreCheck([null, null, ...right.slice(2)], "d")).toMatchObject({ score: 6, grade: "light" });
    expect(scoreCheck([{ do: "answer", say: "Kyoto" }], "d").score).toBe(0);
  });
});
