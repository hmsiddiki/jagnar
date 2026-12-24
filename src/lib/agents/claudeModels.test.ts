import { describe, expect, it } from "vitest";
import {
  BUILT_IN_CLAUDE,
  claudeTalkChoices,
  currentModels,
  familyOf,
  isNewer,
  isRetired,
  mergeRows,
  moreModels,
  priceOf,
  priceWords,
  readModels,
  statusWords,
  versionOf,
  type ClaudeModelRow,
} from "./claudeModels";

/** Claude Code's `initialize` answer as it came on 2026-12-23 (the parts that matter). */
const INITIALIZE = {
  type: "control_response",
  response: {
    subtype: "success",
    request_id: "jagnar-models",
    response: {
      commands: [],
      models: [
        {
          value: "default",
          resolvedModel: "claude-opus-5-6",
          displayName: "Default (recommended)",
          description: "Opus 5.6 · For complex work and everyday tasks",
        },
        {
          value: "opus",
          resolvedModel: "claude-opus-5-6",
          displayName: "Opus",
          description: "Opus 5.6 · For complex work and everyday tasks",
          supportedEffortLevels: ["low", "medium", "high", "xhigh", "max"],
        },
        {
          value: "fable",
          resolvedModel: "claude-fable-5-2",
          displayName: "Fable",
          description: "Fable 5.2 · For your toughest challenges",
        },
        {
          value: "sonnet",
          resolvedModel: "claude-sonnet-5-6",
          displayName: "Sonnet",
          description: "Sonnet 5.6 · Most efficient for simpler tasks",
        },
        {
          value: "haiku",
          resolvedModel: "claude-haiku-5-5",
          displayName: "Haiku",
          description: "Haiku 5.5 · Fastest for quick answers",
        },
      ],
    },
  },
};

const TODAY = "2026-12-23";

describe("Claude Code's models", () => {
  it("reads the initialize answer: default left out, labels from the description", () => {
    const got = readModels(INITIALIZE.response.response.models);
    expect(got.map((m) => [m.value, m.id, m.label, m.family])).toEqual([
      ["opus", "claude-opus-5-6", "Opus 5.6", "opus"],
      ["fable", "claude-fable-5-2", "Fable 5.2", "fable"],
      ["sonnet", "claude-sonnet-5-6", "Sonnet 5.6", "sonnet"],
      ["haiku", "claude-haiku-5-5", "Haiku 5.5", "haiku"],
    ]);
    expect(got[0].efforts).toHaveLength(5);
    // The machine's kept answer reads the same.
    expect(readModels(got)).toEqual(got);
    expect(readModels(null)).toEqual([]);
    expect(readModels([{ value: "x", resolvedModel: "gpt-5" }, 3, null])).toEqual([]);
  });

  it("puts the current models strongest family first, with prices", () => {
    const rows = mergeRows([]);
    const got = currentModels(readModels(INITIALIZE.response.response.models), rows);
    expect(got.map((m) => m.id)).toEqual([
      "claude-fable-5-2",
      "claude-opus-5-6",
      "claude-sonnet-5-6",
      "claude-haiku-5-5",
    ]);
    expect(got[1]).toEqual({ id: "claude-opus-5-6", label: "Opus 5.6", price: [4, 20] });
    // Without an answer: the built-in current ids.
    expect(currentModels(null, rows).map((m) => m.label)).toEqual(["Fable 5.2", "Opus 5.6", "Sonnet 5.6", "Haiku 5.5"]);
  });

  it("names models from the id when Claude Code sends only descriptions, one a family (2.1.329, Windows)", () => {
    const answer = [
      { value: "opus", resolvedModel: "claude-opus-5-5", description: "For complex work and everyday tasks" },
      { value: "fable", resolvedModel: "claude-fable-5-2", description: "For your toughest challenges" },
      { value: "haiku", resolvedModel: "claude-haiku-5-5", description: "Fastest for quick answers" },
      { value: "claude-haiku-4-5-20251001", description: "Fastest for quick answers" },
      { value: "claude-opus-5", description: "Best for everyday, complex tasks" },
      { value: "claude-opus-4-8", description: "Best for everyday, complex tasks" },
      { value: "claude-fable-5-1", description: "Fable 5.1" },
    ];
    const got = readModels(answer);
    expect(got.map((m) => m.label)).toEqual([
      "Opus 5.5",
      "Fable 5.2",
      "Haiku 5.5",
      "Haiku 4.5",
      "Opus 5",
      "Opus 4.8",
      "Fable 5.1",
    ]);
    // A machine's answer kept before the check: its descriptions are named again.
    const kept = got.map((m) => ({ ...m, label: "Best for everyday, complex tasks" }));
    expect(readModels(kept).map((m) => m.label)).toEqual(got.map((m) => m.label));
    // The list: the newest of each family only.
    expect(currentModels(got, mergeRows([])).map((m) => m.label)).toEqual(["Fable 5.2", "Opus 5.5", "Haiku 5.5"]);
  });

  it("offers the two versions just older than each family's current one", () => {
    const rows = mergeRows([]);
    const current = currentModels(null, rows);
    const more = moreModels(current, rows, TODAY);
    expect(more.map((m) => m.id)).toEqual([
      "claude-fable-5-1",
      "claude-fable-5",
      "claude-opus-5-5",
      "claude-opus-5",
      "claude-sonnet-5-5",
      "claude-sonnet-5",
      "claude-haiku-4-5",
    ]);
    expect(more.every((m) => m.older && m.status === "served")).toBe(true);
    // A newer current model moves the window: Opus 5 drops out of the two.
    const newer = currentModels([{ value: "opus", id: "claude-opus-5-7", label: "Opus 5.7", family: "opus" }], rows);
    expect(moreModels(newer, rows, TODAY).map((m) => m.id)).toEqual(["claude-opus-5-6", "claude-opus-5-5"]);
  });

  it("leaves retired ones out and shows a retiring one's day", () => {
    const release: ClaudeModelRow[] = [
      { id: "claude-opus-5-5", label: "Opus 5.5", family: "opus", price: [4, 20], status: "retired" },
      {
        id: "claude-sonnet-5-5",
        label: "Sonnet 5.5",
        family: "sonnet",
        price: [2, 10],
        status: "retiring",
        retires: "2027-03-01",
      },
    ];
    const rows = mergeRows(release);
    const more = moreModels(currentModels(null, rows), rows, TODAY);
    expect(more.map((m) => m.id)).not.toContain("claude-opus-5-5");
    expect(more.filter((m) => familyOf(m.id) === "opus").map((m) => m.id)).toEqual(["claude-opus-5"]);
    const sonnet = more.find((m) => m.id === "claude-sonnet-5-5")!;
    expect(statusWords(sonnet)).toBe("retires 2027-03-01");
    // From its day on it counts as retired.
    expect(isRetired(release[1], "2027-03-01")).toBe(true);
    expect(moreModels(currentModels(null, rows), rows, "2027-03-02").map((m) => m.id)).not.toContain(
      "claude-sonnet-5-5",
    );
  });

  it("prices: the release first, the built-in table second, else the family's newest known price", () => {
    const release: ClaudeModelRow[] = [{ id: "claude-opus-5-6", label: "Opus 5.6", family: "opus", price: [3, 15] }];
    const rows = mergeRows(release);
    expect(priceOf("claude-opus-5-6", rows)).toEqual([3, 15]);
    expect(priceOf("claude-opus-5", rows)).toEqual([5, 25]);
    // A brand-new model with no row: its family's newest known price.
    expect(priceOf("claude-opus-6", rows)).toEqual([3, 15]);
    expect(priceOf("claude-haiku-6", mergeRows([]))).toEqual([0.1, 0.5]);
    expect(priceOf("claude-lyric-1", rows)).toBeUndefined();
    expect(
      currentModels([{ value: "opus", id: "claude-opus-6", label: "Opus 6", family: "opus" }], rows)[0].price,
    ).toEqual([3, 15]);
  });

  it("compares versions by their parts", () => {
    expect(versionOf("claude-haiku-4-5-20251001")).toEqual([4, 5]);
    expect(isNewer("claude-opus-5-6", "claude-opus-5-5")).toBe(true);
    expect(isNewer("claude-opus-5-5", "claude-opus-5")).toBe(true);
    expect(isNewer("claude-opus-5", "claude-opus-5-1")).toBe(false);
    expect(familyOf("claude-sonnet-5-6")).toBe("sonnet");
    expect(familyOf("ollama/qwen")).toBe("");
  });

  it("offers Haiku 5.5 as the quickest, cheapest voice talker", () => {
    const rows = mergeRows([]);
    const current = currentModels(null, rows);
    const choices = claudeTalkChoices([...current, ...moreModels(current, rows, TODAY)]);
    expect(choices[0]).toEqual({ id: "claude-haiku-5-5", label: "Haiku 5.5 · paid, $0.1 / $0.5 per M" });
    // Every row says it is paid, the cheapest too.
    expect(choices.every((c) => c.label.includes("paid"))).toBe(true);
    expect(choices.find((c) => c.id === "claude-haiku-4-5")?.label).toBe(
      "Haiku 4.5 · paid, $1 / $5 per M · earlier version",
    );
    expect(priceWords([0.1, 0.5])).toBe("$0.1 / $0.5 per M");
  });

  it("the built-in table lists each id once", () => {
    expect(new Set(BUILT_IN_CLAUDE.map((r) => r.id)).size).toBe(BUILT_IN_CLAUDE.length);
  });
});
