import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

const invoke = vi.fn();
vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: (...a: unknown[]) => invoke(...a) }));
/** What reached the master: the command and its arguments. */
const sent = (cmd: string, args: object) => expect.objectContaining({ cmd, args: args as Record<string, unknown> });

import { api } from "$lib/api";
import {
  POLL_MAX_MS,
  POLL_MIN_MS,
  SOON_MS,
  machineRoad,
  roadText,
  nextPollWait,
  planFiles,
  planPoll,
  touchesPlan,
} from "./livePlan";

beforeEach(() => invoke.mockReset());

describe("how often the open plan is looked at (PLAN-LIVE-VIEW step 5)", () => {
  it("doubles the wait while nothing changes, up to 30 s, and is quick again after a change", () => {
    let wait = POLL_MIN_MS;
    const seen: number[] = [];
    for (let i = 0; i < 5; i++) seen.push((wait = nextPollWait(wait, false, false)));
    expect(seen).toEqual([8000, 16000, POLL_MAX_MS, POLL_MAX_MS, POLL_MAX_MS]);
    expect(nextPollWait(wait, true, false)).toBe(POLL_MIN_MS);
  });

  it("looks every 8 s at most while a run of the project works", () => {
    expect(nextPollWait(POLL_MAX_MS, false, true)).toBe(8000);
    expect(nextPollWait(POLL_MIN_MS, false, true)).toBe(8000);
    expect(nextPollWait(8000, true, true)).toBe(POLL_MIN_MS);
  });
});

describe("the project's plans", () => {
  it("come from the master's own plan list", async () => {
    invoke.mockResolvedValueOnce(["PLAN.md"]);
    expect(await planFiles("p1")).toEqual(["PLAN.md"]);
    expect(invoke).toHaveBeenCalledWith("remote_call", sent("files_plans", { projectId: "p1" }));
  });

  it("an older master lists every Markdown file instead", async () => {
    invoke.mockRejectedValueOnce("This master does not know the command files_plans.");
    invoke.mockResolvedValueOnce(["PLAN.md", "README.md"]);
    expect(await planFiles("p1")).toEqual(["PLAN.md", "README.md"]);
    expect(invoke).toHaveBeenLastCalledWith("remote_call", sent("files_markdown", { projectId: "p1" }));
  });

  it("another error is not hidden", async () => {
    invoke.mockRejectedValueOnce("The project folder is gone.");
    await expect(planFiles("p1")).rejects.toBe("The project folder is gone.");
    expect(invoke).toHaveBeenCalledTimes(1);
  });
});

describe("a plan read again", () => {
  const file = { path: "PLAN.md", text: "# Plan", hash: "h2" };

  it("sends the hash it has and gets nothing back while the file is the same", async () => {
    invoke.mockResolvedValueOnce({ hash: "h1", same: true });
    expect(await api.files.readIfChanged("p1", "PLAN.md", "h1")).toBeNull();
    expect(invoke).toHaveBeenCalledWith(
      "remote_call",
      sent("files_read", { projectId: "p1", path: "PLAN.md", unlessHash: "h1" }),
    );
  });

  it("gets the new text once it changed", async () => {
    invoke.mockResolvedValueOnce(file);
    expect(await api.files.readIfChanged("p1", "PLAN.md", "h1")).toEqual(file);
  });

  it("an older master sends the text anyway: the same hash still counts as unchanged", async () => {
    invoke.mockResolvedValueOnce(file);
    expect(await api.files.readIfChanged("p1", "PLAN.md", "h2")).toBeNull();
  });

  it("with no hash yet the whole file is read", async () => {
    invoke.mockResolvedValueOnce(file);
    expect(await api.files.readIfChanged("p1", "PLAN.md", "")).toEqual(file);
    expect(invoke).toHaveBeenCalledWith(
      "remote_call",
      sent("files_read", { projectId: "p1", path: "PLAN.md", unlessHash: null }),
    );
  });
});

describe("how the machine on screen is reached", () => {
  it("says direct or relay only for a machine paired by relay that is on", () => {
    expect(machineRoad(true, { state: "on", direct: true })).toBe("direct");
    expect(machineRoad(true, { state: "on" })).toBe("relay");
    expect(machineRoad(true, { state: "connecting" })).toBe("");
    expect(machineRoad(false, { state: "on", direct: true })).toBe("");
  });

  it("names the relay's place in the status line, following a move (PLAN-MULTI-RELAY 5)", () => {
    expect(roadText(true, { state: "on", direct: true, relay: "Bangladesh" })).toBe("direct");
    expect(roadText(true, { state: "on", relay: "Bangladesh" })).toBe("via relay (Bangladesh)");
    expect(roadText(true, { state: "on", relay: "Germany" })).toBe("via relay (Germany)");
    // An older master tells no relay.
    expect(roadText(true, { state: "on" })).toBe("via relay");
    expect(roadText(true, { state: "connecting", relay: "Germany" })).toBe("");
    expect(roadText(false, { state: "on", relay: "Germany" })).toBe("");
  });
});

describe("a project's runs", () => {
  it("are asked for one plan file and a count", async () => {
    invoke.mockResolvedValueOnce([]);
    await api.runs.list("p1", { file: "PLAN.md", limit: 1 });
    expect(invoke).toHaveBeenCalledWith(
      "remote_call",
      sent("runs_list", { projectId: "p1", file: "PLAN.md", limit: 1 }),
    );
  });
});

describe("a change the folder watch reports", () => {
  const note = (paths: string[], all = false, projectId = "p1") => ({ projectId, paths, all });
  it("makes the plan be looked at only when it is the open plan of this project, or too many to list", () => {
    expect(touchesPlan(note(["docs/PLAN.md"]), "p1", "docs/PLAN.md")).toBe(true);
    expect(touchesPlan(note(["docs/PLAN.md"]), "p1", "docs\\PLAN.md")).toBe(true);
    expect(touchesPlan(note(["src/a.ts", "README.md"]), "p1", "docs/PLAN.md")).toBe(false);
    expect(touchesPlan(note([], true), "p1", "docs/PLAN.md")).toBe(true);
    expect(touchesPlan(note(["docs/PLAN.md"], false, "p2"), "p1", "docs/PLAN.md")).toBe(false);
  });
});

describe("the chain of looks at an open plan", () => {
  const setup = (changes: boolean[] = []) => {
    let inFlight = 0;
    let most = 0;
    const times: number[] = [];
    let release: (() => void) | null = null;
    const o = {
      slow: false,
      look: vi.fn(async () => {
        inFlight++;
        most = Math.max(most, inFlight);
        times.push(Date.now());
        if (o.slow) await new Promise<void>((r) => (release = r));
        inFlight--;
        return changes.shift() ?? false;
      }),
      running: () => false,
      hidden: () => false,
    };
    return { o, times, most: () => most, release: () => release?.() };
  };
  beforeEach(() => vi.useFakeTimers({ now: 0 }));
  afterEach(() => vi.useRealTimers());

  it("waits longer while nothing changes", async () => {
    const t = setup();
    const p = planPoll(t.o);
    await vi.advanceTimersByTimeAsync(4000 + 8000 + 16000 + 30000);
    expect(t.times).toEqual([4000, 12000, 28000, 58000]);
    p.stop();
  });

  it("a reported change is looked at at once, and the waits start short again", async () => {
    const t = setup();
    const p = planPoll(t.o);
    await vi.advanceTimersByTimeAsync(4000 + 8000 + 5000);
    p.soon();
    await vi.advanceTimersByTimeAsync(SOON_MS + 8000);
    // At once, then 8 s later (the short waits again, not the 16 s they had grown to).
    expect(t.times).toEqual([4000, 12000, 17000 + SOON_MS, 17000 + SOON_MS + 8000]);
    p.stop();
  });

  it("a change during a look is looked at right after it, never by a second chain", async () => {
    const t = setup();
    const p = planPoll(t.o);
    t.o.slow = true;
    await vi.advanceTimersByTimeAsync(4000);
    p.soon();
    p.soon();
    t.o.slow = false;
    t.release();
    await vi.advanceTimersByTimeAsync(SOON_MS);
    expect(t.times).toEqual([4000, 4000 + SOON_MS]);
    await vi.advanceTimersByTimeAsync(60_000);
    expect(t.most()).toBe(1);
    p.stop();
  });

  it("nothing is looked at while hidden, nor after it stops", async () => {
    const t = setup();
    let hidden = true;
    const p = planPoll({ ...t.o, hidden: () => hidden });
    await vi.advanceTimersByTimeAsync(60_000);
    expect(t.o.look).not.toHaveBeenCalled();
    hidden = false;
    p.soon();
    await vi.advanceTimersByTimeAsync(SOON_MS);
    expect(t.o.look).toHaveBeenCalledTimes(1);
    p.stop();
    await vi.advanceTimersByTimeAsync(60_000);
    expect(t.o.look).toHaveBeenCalledTimes(1);
  });
});
