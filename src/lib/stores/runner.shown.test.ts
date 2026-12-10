import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/** The streams the runner opened, so a test can send on them as a master would. */
const channels: { onmessage: ((m: unknown) => void) | null }[] = [];
vi.mock("@tauri-apps/api/core", () => ({
  Channel: class {
    onmessage: ((m: unknown) => void) | null = null;
    constructor() {
      channels.push(this);
    }
  },
  invoke: vi.fn(),
}));
let shown: string | null = null;
const owners = new Map<string, string>();
const callOn = vi.fn();
vi.mock("$lib/remote", async (orig) => ({
  ...(await orig<object>()),
  shownMachine: () => shown,
  ownerOf: (id: unknown) => (typeof id === "string" ? (owners.get(id) ?? null) : null),
  callOn: (...a: unknown[]) => callOn(...a),
  onThisPcLinkEnd: async () => {},
}));

let api: typeof import("$lib/api").api;
let agent: typeof import("./agent.svelte").agent;
let runner: typeof import("./runner.svelte").runner;

/** A master's view of a run at work in step session `sessionId`. */
function busy(projectId: string, sessionId: string): import("$lib/api").RunView {
  return {
    projectId,
    run: null,
    running: true,
    finishing: false,
    waitingAnswers: 0,
    waitingUntil: null,
    currentModel: "fable",
    notices: [],
    pausing: false,
    stopping: false,
    checking: false,
    sessionId,
    waitingMessages: 0,
    error: null,
  };
}

describe("the window shows only the selected machine's run (F23, Zorin 2026-12-10)", () => {
  beforeEach(async () => {
    // Each case starts with a window of its own (the stores keep the run they show).
    vi.resetModules();
    ({ api } = await import("$lib/api"));
    ({ agent } = await import("./agent.svelte"));
    ({ runner } = await import("./runner.svelte"));
    shown = null;
    owners.clear();
    channels.length = 0;
    callOn.mockReset();
    vi.spyOn(api.planRun, "active").mockResolvedValue([]);
    vi.spyOn(api.agent, "sessions").mockResolvedValue([]);
    vi.spyOn(agent, "select").mockResolvedValue();
  });
  afterEach(() => vi.restoreAllMocks());

  it("a master that connects while This PC is shown does not bring its run's step into the chat", async () => {
    owners.set("b6", "windows");
    callOn.mockImplementation(async (machine: string | null, cmd: string, args: { projectId?: string }) => {
      if (machine === "windows" && cmd === "plan_run_active") return ["b6"];
      if (machine === "windows" && cmd === "plan_run_watch") return busy(args.projectId ?? "", "s-windows-step");
      return [];
    });
    await runner.masterConnected("windows");
    await Promise.resolve();
    expect(runner.running).toBe(false);
    expect(agent.planSessionId).toBeNull();
    expect(agent.select).not.toHaveBeenCalled();
  });

  it("a master's run stream heard after another machine was picked does not drive the chat", async () => {
    owners.set("b7", "windows");
    shown = "windows";
    callOn.mockImplementation(async (machine: string | null, cmd: string, args: { projectId?: string }) => {
      if (machine === "windows" && cmd === "plan_run_watch")
        return { ...busy(args.projectId ?? "", ""), running: false };
      return [];
    });
    await runner.loadLast("b7");
    expect(channels).toHaveLength(1);
    // This PC picked in the machines dropdown; the master's stream goes on and tells of a step at work.
    shown = null;
    channels[0].onmessage?.({ kind: "view", view: busy("b7", "s-windows-step") });
    channels[0].onmessage?.({
      kind: "agent",
      sessionId: "s-windows-step",
      event: { kind: "session", session: { id: "s-windows-step", status: "running" } },
    });
    await Promise.resolve();
    expect(runner.running).toBe(false);
    expect(agent.planSessionId).toBeNull();
    expect(agent.select).not.toHaveBeenCalled();
    expect(agent.sessions.some((s) => s.id === "s-windows-step")).toBe(false);
  });

  it("another machine picked: the run shown from the machine before leaves the window, and comes back with it", async () => {
    owners.set("b8", "windows");
    shown = "windows";
    callOn.mockImplementation(async (machine: string | null, cmd: string, args: { projectId?: string }) => {
      if (machine === "windows" && cmd === "plan_run_watch") return busy(args.projectId ?? "", "s-windows-step");
      if (cmd === "plan_run_watch") throw new Error("no stream in this test");
      return [];
    });
    vi.spyOn(api.planRun, "state").mockImplementation(async (projectId) =>
      projectId === "b8" ? busy("b8", "s-windows-step") : { ...busy(projectId, ""), running: false },
    );
    await runner.loadLast("b8");
    expect(runner.running).toBe(true);
    expect(agent.planSessionId).toBe("s-windows-step");
    shown = null;
    runner.switched();
    expect(runner.running).toBe(false);
    expect(runner.run).toBeNull();
    expect(agent.planSessionId).toBeNull();
    // This PC's own plan shows its own last run (it was kept out while the master's run still showed).
    await runner.loadLast("b4");
    expect(api.planRun.state).toHaveBeenLastCalledWith("b4");
    // Back on the master: its run is read from it again.
    shown = "windows";
    runner.switched();
    await runner.loadLast("b8");
    expect(runner.running).toBe(true);
    expect(agent.planSessionId).toBe("s-windows-step");
  });
});
