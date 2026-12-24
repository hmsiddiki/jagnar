import { describe, expect, it } from "vitest";
import { DEFAULT_NOTIFICATIONS, parseNotifications, parseSettings } from "./settings.svelte";

describe("parseSettings: budget and rules", () => {
  it("keeps a sane budget and clean rules", () => {
    const s = parseSettings(
      JSON.stringify({
        monthlyBudgetUsd: -5,
        rules: { p1: { docs: "claude-haiku-5-5", ui: "two words", tests: "" }, p2: "nonsense" },
      }),
    );
    expect(s.monthlyBudgetUsd).toBe(0);
    expect(s.rules).toEqual({ p1: { docs: "claude-haiku-5-5" } });
    expect(parseSettings(JSON.stringify({ monthlyBudgetUsd: 25 })).monthlyBudgetUsd).toBe(25);
  });

  it("keeps the judge's learn-after count between 2 and 20, 3 by default", () => {
    expect(parseSettings(null).judge_learn_after).toBe(3);
    expect(parseSettings(JSON.stringify({ judge_learn_after: 5 })).judge_learn_after).toBe(5);
    expect(parseSettings(JSON.stringify({ judge_learn_after: 1 })).judge_learn_after).toBe(2);
    expect(parseSettings(JSON.stringify({ judge_learn_after: 99 })).judge_learn_after).toBe(20);
    expect(parseSettings(JSON.stringify({ judge_learn_after: "x" })).judge_learn_after).toBe(3);
  });
});

describe("parseSettings", () => {
  it("gives every agent its defaults", () => {
    const s = parseSettings(null);
    expect(s.agent).toBe("claude-code");
    expect(s.agents["claude-code"]).toEqual({
      model: "claude-sonnet-5-6",
      mode: "default",
      effort: "medium",
      baseUrl: "",
      indexTools: true,
      browserTools: true,
    });
  });

  it("carries over settings saved before agents had their own section", () => {
    const s = parseSettings(
      JSON.stringify({
        defaultModel: "claude-haiku-5-5",
        defaultMode: "auto",
        agentBaseUrl: " http://127.0.0.1:8787 ",
      }),
    );
    expect(s.agents["claude-code"]).toMatchObject({
      model: "claude-haiku-5-5",
      mode: "auto",
      baseUrl: "http://127.0.0.1:8787",
    });
  });

  it("drops unknown modes and effort levels and model names with spaces", () => {
    const s = parseSettings(
      JSON.stringify({ agents: { "claude-code": { mode: "bypassPermissions", effort: "huge", model: "two words" } } }),
    );
    expect(s.agents["claude-code"]).toMatchObject({ mode: "default", effort: "medium", model: "claude-sonnet-5-6" });
  });
});

describe("appearance (15h)", () => {
  it("keeps sizes within what stays readable", () => {
    expect(parseSettings(null).appearance).toEqual({ editorFontSize: 13, uiScale: 100, minimap: false });
    expect(parseSettings(JSON.stringify({ appearance: { editorFontSize: 99, uiScale: 10 } })).appearance).toEqual({
      editorFontSize: 24,
      uiScale: 80,
      minimap: false,
    });
  });

  it("keeps the minimap off unless switched on (15i part 4)", () => {
    expect(parseSettings(JSON.stringify({ appearance: { minimap: true } })).appearance.minimap).toBe(true);
    expect(parseSettings(JSON.stringify({ appearance: { minimap: "yes" } })).appearance.minimap).toBe(false);
  });
});

describe("notification settings (24u part 4, session B)", () => {
  it("defaults when missing and keeps good values", () => {
    expect(parseSettings(null).notifications).toEqual(DEFAULT_NOTIFICATIONS);
    const kept = {
      desktop: false,
      what: "all",
      bundle: false,
      quiet: true,
      quietFrom: 60,
      quietTo: 420,
      chatPrompts: "notify",
    };
    expect(parseNotifications(kept)).toEqual(kept);
  });

  it("falls back on odd values", () => {
    const n = parseNotifications({
      desktop: "yes",
      what: "loud",
      quiet: 1,
      quietFrom: 5000,
      quietTo: -3,
      chatPrompts: "loud",
    });
    expect(n).toEqual({ ...DEFAULT_NOTIFICATIONS, quietFrom: 1439, quietTo: 0 });
  });
});

describe("parseSettings: start-up list", () => {
  const item = (id: string, enabled: boolean) => ({ id, name: id, command: "node x.js", waitFor: "", enabled });

  it("gives every parse its own list, never growing or shared", () => {
    const json = JSON.stringify({ startup: [item("a", true)] });
    const first = parseSettings(json);
    const second = parseSettings(json);
    expect(first.startup).toHaveLength(1);
    expect(second.startup).toHaveLength(1);
    expect(second.startup).not.toBe(first.startup);
    // Another machine's settings with no list never show the one parsed before.
    expect(parseSettings(JSON.stringify({})).startup).toEqual([]);
    expect(parseSettings(null).startup).toEqual([]);
  });

  it("keeps one entry per item when it is turned off", () => {
    const on = parseSettings(JSON.stringify({ startup: [item("a", true)] }));
    const off = parseSettings(JSON.stringify({ ...on, startup: on.startup.map((i) => ({ ...i, enabled: false })) }));
    expect(off.startup).toEqual([{ ...item("a", false) }]);
  });
});

describe("parseSettings: a device reached by its keys (PLAN-ACCOUNT-DEVICES 5/6)", () => {
  it("keeps which of your devices an account entry is, and nothing else under it", () => {
    const entry = { id: "account-s-3", name: "Test Laptop", target: "account", autoConnect: true };
    const s = parseSettings(JSON.stringify({ masters: [{ ...entry, account: { device: " s-3 ", extra: 1 } }] }));
    expect(s.masters[0].account).toEqual({ device: "s-3" });
    expect(s.masters[0].target).toBe("account");
    expect(parseSettings(JSON.stringify({ masters: [{ ...entry, account: { device: "" } }] })).masters[0].account).toBe(
      undefined,
    );
  });
});
