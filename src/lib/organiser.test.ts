import { describe, expect, it } from "vitest";
import type { Task } from "$lib/stores/tasks.svelte";
import {
  dayBucket,
  dayStart,
  groupByProject,
  groupReminders,
  inAnHour,
  matchesProject,
  projectOfFilter,
  quickReminder,
  todayView,
} from "./organiser";

// Local times, so the checks hold in any time zone: Tuesday 22 December 2026, 23:30.
const at = (d: number, h: number, m = 0) => new Date(2026, 11, d, h, m).getTime();
const NOW = at(22, 23, 30);

function task(over: Partial<Task>): Task {
  return {
    id: over.id ?? "t",
    kind: "reminder",
    title: "test reminder",
    projectId: null,
    jobs: [{ kind: "remind", text: "test reminder" }],
    schedule: { kind: "once", at: over.nextAt ?? 0 },
    missed: "once",
    tell: ["banner"],
    state: "on",
    nextAt: null,
    lastAt: null,
    lastOk: null,
    lastText: "",
    createdAt: 0,
    updatedAt: 0,
    running: false,
    ...over,
  };
}

describe("dayBucket", () => {
  it("splits at local midnight", () => {
    expect(dayBucket(at(22, 23, 29), NOW)).toBe("overdue");
    expect(dayBucket(at(22, 23, 59), NOW)).toBe("today");
    expect(dayBucket(at(23, 0, 0), NOW)).toBe("week");
    expect(dayBucket(at(28, 23, 59), NOW)).toBe("week");
    expect(dayBucket(at(29, 0, 0), NOW)).toBe("later");
  });

  it("just after midnight, yesterday evening is overdue and the evening ahead is today", () => {
    const early = at(23, 0, 5);
    expect(dayBucket(at(22, 23, 50), early)).toBe("overdue");
    expect(dayBucket(at(23, 20, 0), early)).toBe("today");
    expect(dayStart(early)).toBe(at(23, 0));
    expect(dayStart(early, 1)).toBe(at(24, 0));
  });
});

describe("groupReminders", () => {
  it("groups by day, sorts by time, keeps done and paused apart", () => {
    const list = [
      task({ id: "late", nextAt: at(22, 9) }),
      task({ id: "tonight", nextAt: at(22, 23, 45) }),
      task({ id: "fri", nextAt: at(25, 10) }),
      task({ id: "thu", nextAt: at(24, 10) }),
      task({ id: "jan", nextAt: at(40, 10) }),
      task({ id: "paused", state: "paused", nextAt: null }),
      task({ id: "came", state: "done", lastAt: at(22, 8) }),
      task({ id: "job", kind: "task", nextAt: at(22, 23, 40) }),
    ];
    const g = groupReminders(list, NOW);
    expect(g.overdue.map((t) => t.id)).toEqual(["late"]);
    expect(g.today.map((t) => t.id)).toEqual(["tonight"]);
    expect(g.week.map((t) => t.id)).toEqual(["thu", "fri"]);
    expect(g.later.map((t) => t.id)).toEqual(["jan", "paused"]);
    expect(g.done.map((t) => t.id)).toEqual(["came"]);
  });
});

describe("the project filter", () => {
  it("passes all, only those with no project, or one project", () => {
    expect(matchesProject("p1", "all")).toBe(true);
    expect(matchesProject(null, "all")).toBe(true);
    expect(matchesProject(null, "none")).toBe(true);
    expect(matchesProject("", "none")).toBe(true);
    expect(matchesProject("p1", "none")).toBe(false);
    expect(matchesProject("p1", "p1")).toBe(true);
    expect(matchesProject("p2", "p1")).toBe(false);
    expect(matchesProject(null, "p1")).toBe(false);
  });

  it("gives a new item the picked project only", () => {
    expect(projectOfFilter("all")).toBeNull();
    expect(projectOfFilter("none")).toBeNull();
    expect(projectOfFilter("p1")).toBe("p1");
  });
});

describe("groupByProject", () => {
  it("follows the projects' order, unknown ones after, no project last", () => {
    const list = [
      task({ id: "a", kind: "task", projectId: null }),
      task({ id: "b", kind: "task", projectId: "p2" }),
      task({ id: "c", kind: "task", projectId: "gone" }),
      task({ id: "d", kind: "task", projectId: "p1", nextAt: at(23, 9) }),
      task({ id: "e", kind: "task", projectId: "p1", nextAt: at(22, 23, 50) }),
    ];
    const g = groupByProject(list, ["p1", "p2"]);
    expect(g.map((x) => x.projectId)).toEqual(["p1", "p2", "gone", null]);
    expect(g[0].items.map((t) => t.id)).toEqual(["e", "d"]);
  });
});

describe("todayView", () => {
  it("shows running and failed tasks, reminders by day and the voice's recent adds once each", () => {
    const list = [
      task({ id: "run", kind: "task", running: true, lastOk: false }),
      task({ id: "fail", kind: "task", lastOk: false }),
      task({ id: "failDone", kind: "task", lastOk: false, state: "done" }),
      task({ id: "late", nextAt: at(22, 10), from: "voice", createdAt: NOW - 3_600_000 }),
      task({ id: "soon", nextAt: at(22, 23, 55) }),
      task({ id: "wed", nextAt: at(23, 9) }),
      task({ id: "far", nextAt: at(40, 9), from: "voice", createdAt: NOW - 60_000 }),
      task({ id: "old", nextAt: at(41, 9), from: "voice", createdAt: NOW - 2 * 86_400_000 }),
      task({ id: "came", state: "done", from: "voice", createdAt: NOW - 60_000 }),
      task({ id: "byHand", nextAt: at(42, 9), createdAt: NOW - 60_000 }),
    ];
    const v = todayView(list, NOW, new Set(["came"]));
    expect(v.running.map((t) => t.id)).toEqual(["run"]);
    expect(v.failed.map((t) => t.id)).toEqual(["fail"]);
    expect(v.overdue.map((t) => t.id)).toEqual(["late"]);
    expect(v.today.map((t) => t.id)).toEqual(["soon"]);
    expect(v.week.map((t) => t.id)).toEqual(["wed"]);
    expect(v.byVoice.map((t) => t.id)).toEqual(["far"]);
  });
});

describe("quickReminder", () => {
  it("makes a one-off reminder with the filter's project", () => {
    const r = quickReminder("  test reminder ", "2026-12-23T09:00", "p1");
    expect(r).toEqual({
      kind: "reminder",
      title: "test reminder",
      projectId: "p1",
      jobs: [{ kind: "remind", text: "test reminder" }],
      schedule: { kind: "once", at: at(23, 9) },
    });
    expect(quickReminder("x", "2026-12-23T09:00", "none")).toMatchObject({ projectId: null });
  });

  it("says what is missing", () => {
    expect(quickReminder("  ", "2026-12-23T09:00", "all")).toBe("What should the reminder say?");
    expect(quickReminder("test reminder", "", "all")).toBe("When should it come?");
  });

  it("starts the time box in an hour on the next 5 minutes", () => {
    expect(inAnHour(at(22, 10, 2))).toBe(at(22, 11, 5));
    expect(inAnHour(at(22, 10, 0))).toBe(at(22, 11, 0));
  });
});
