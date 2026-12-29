import { describe, expect, it, vi } from "vitest";

const store = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (k: string) => store.get(k) ?? null,
  setItem: (k: string, v: string) => store.set(k, v),
  removeItem: (k: string) => store.delete(k),
});

const { judgeTabs } = await import("$lib/stores/judgeTabs.svelte");
const { JUDGE_TABS_KEY, closeTab, judgeTabOf, judgeTitle, openTab, parseTabs, showChat } = await import("./judgeTabs");

describe("judge tabs", () => {
  it("opens a plan's tab and shows it", () => {
    const all = openTab({}, "p1", 7, "Judge: Quran app");
    expect(all.p1).toEqual({ tabs: [{ planId: 7, title: "Judge: Quran app" }], active: 7 });
  });

  it("focuses a tab already open instead of adding it twice", () => {
    let all = openTab({}, "p1", 7, "Judge: A");
    all = openTab(all, "p1", 8, "Judge: B");
    all = openTab(all, "p1", 7, "Judge: A");
    expect(all.p1.tabs.map((t) => t.planId)).toEqual([7, 8]);
    expect(all.p1.active).toBe(7);
  });

  it("closing a shown tab shows the chat; the last one closed leaves no entry", () => {
    let all = openTab({}, "p1", 7, "Judge: A");
    all = openTab(all, "p1", 8, "Judge: B");
    all = closeTab(all, "p1", 8);
    expect(all.p1).toEqual({ tabs: [{ planId: 7, title: "Judge: A" }], active: null });
    all = closeTab(all, "p1", 7);
    expect(all.p1).toBeUndefined();
  });

  it("showing the chat keeps the judge tabs", () => {
    const all = showChat(openTab({}, "p1", 7, "Judge: A"), "p1");
    expect(all.p1).toEqual({ tabs: [{ planId: 7, title: "Judge: A" }], active: null });
  });

  it("keeps tabs per project", () => {
    let all = openTab({}, "p1", 7, "Judge: A");
    all = openTab(all, "p2", 7, "Judge: Other");
    expect(all.p1.tabs[0].title).toBe("Judge: A");
    expect(all.p2.tabs[0].title).toBe("Judge: Other");
  });

  it("titles a plan by its title, else its file", () => {
    expect(judgeTitle("Quran app", "PLAN.md")).toBe("Judge: Quran app");
    expect(judgeTitle("", "PLAN.md")).toBe("Judge: PLAN.md");
  });

  it("reads kept tabs back and leaves out malformed ones", () => {
    const raw = JSON.stringify({
      p1: { tabs: [{ planId: 3, title: "Judge: A" }, { planId: "x" }], active: 3 },
      p2: { tabs: [], active: null },
      p3: { tabs: [{ planId: 4, title: "Judge: B" }], active: 99 },
    });
    expect(parseTabs(raw)).toEqual({
      p1: { tabs: [{ planId: 3, title: "Judge: A" }], active: 3 },
      p3: { tabs: [{ planId: 4, title: "Judge: B" }], active: null },
    });
    expect(parseTabs("not json")).toEqual({});
    expect(parseTabs(null)).toEqual({});
  });

  it("a judge question's Inbox item names its plan's tab; other items name none", () => {
    const item = {
      source: { kind: "judge-question", project: "p1", plan: "PLAN.md", planId: 5 },
      form: { type: "chat-question", chat: "Judge: Quran app" },
    };
    expect(judgeTabOf(item)).toEqual({ projectId: "p1", planId: 5, title: "Judge: Quran app" });
    expect(judgeTabOf({ source: { kind: "hold" }, form: null })).toBeNull();
  });
});

describe("judge tabs store", () => {
  it("survives a reload, a finished plan's tab included, and closing never touches the run", () => {
    store.clear();
    judgeTabs.reload();
    judgeTabs.open("p1", 11, "Judge: Finished plan");
    judgeTabs.open("p1", 12, "Judge: Running plan");
    judgeTabs.chat("p1");
    expect(JSON.parse(store.get(JUDGE_TABS_KEY) ?? "{}").p1.tabs).toHaveLength(2);

    judgeTabs.reload();
    expect(judgeTabs.of("p1").tabs.map((t) => t.title)).toEqual(["Judge: Finished plan", "Judge: Running plan"]);
    expect(judgeTabs.shown("p1")).toBeNull();

    judgeTabs.focus("p1", 11);
    expect(judgeTabs.shown("p1")).toBe(11);
    judgeTabs.close("p1", 11);
    judgeTabs.reload();
    expect(judgeTabs.of("p1")).toEqual({ tabs: [{ planId: 12, title: "Judge: Running plan" }], active: null });
    expect(judgeTabs.of("p2").tabs).toEqual([]);
  });

  it("moves a project's tick when judge lines may have changed, only when it has a judge tab", () => {
    store.clear();
    judgeTabs.reload();
    judgeTabs.heard("p9");
    expect(judgeTabs.ticks.p9).toBeUndefined();
    judgeTabs.open("p9", 1, "Judge: A");
    judgeTabs.heard("p9");
    judgeTabs.heard("p9");
    expect(judgeTabs.ticks.p9).toBe(2);
  });
});
