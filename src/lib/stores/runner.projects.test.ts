import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

/** The streams the runner opened, one per followed project, so a test can send on them as the master would. */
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
const callOn = vi.fn();
vi.mock("$lib/remote", async (orig) => ({
  ...(await orig<object>()),
  shownMachine: () => null,
  ownerOf: () => null,
  callOn: (...a: unknown[]) => callOn(...a),
  onThisPcLinkEnd: async () => {},
}));

let api: typeof import("$lib/api").api;
let agent: typeof import("./agent.svelte").agent;
let runner: typeof import("./runner.svelte").runner;

function view(projectId: string, running: boolean, sessionId = ""): import("$lib/api").RunView {
  return {
    projectId,
    run: null,
    running,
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

describe("one window, several projects' runs at once (F8)", () => {
  beforeEach(async () => {
    vi.resetModules();
    ({ api } = await import("$lib/api"));
    ({ agent } = await import("./agent.svelte"));
    ({ runner } = await import("./runner.svelte"));
    channels.length = 0;
    callOn.mockReset();
    callOn.mockImplementation(async (_m: string | null, cmd: string, args: { projectId?: string }) =>
      cmd === "plan_run_watch" ? view(args.projectId ?? "", false) : [],
    );
    vi.spyOn(api.planRun, "active").mockResolvedValue([]);
    vi.spyOn(api.agent, "sessions").mockResolvedValue([]);
    vi.spyOn(agent, "select").mockResolvedValue();
  });
  afterEach(() => vi.restoreAllMocks());

  it("keeps each project's run apart: the Run button is off only for the project with its own run", async () => {
    runner.focus("pa");
    runner.focus("pb");
    await Promise.resolve();
    await Promise.resolve();
    // Project A's run starts (heard on A's stream) while B is the one shown.
    channels[0].onmessage?.({ kind: "view", view: view("pa", true, "s-a") });
    expect(runner.busyIn("pa")).toBe(true);
    expect(runner.busyIn("pb")).toBe(false);
    // The shown one is B: A's run does not take the panel or the chat.
    expect(runner.running).toBe(false);
    expect(agent.planSessionId).toBeNull();
    // B can start its own run at the same time.
    channels[1].onmessage?.({ kind: "view", view: view("pb", true, "s-b") });
    expect(runner.busyIn("pa") && runner.busyIn("pb")).toBe(true);
    expect(runner.running).toBe(true);
    expect(agent.planSessionId).toBe("s-b");
    // Opening A shows A's own run, with its own step in the chat.
    runner.focus("pa");
    expect(runner.running).toBe(true);
    expect(agent.planSessionId).toBe("s-a");
    expect(runner.busyIn("pb")).toBe(true);
    // A's run ends: B's goes on, A's button is free again.
    channels[0].onmessage?.({ kind: "view", view: view("pa", false) });
    expect(runner.busyIn("pa")).toBe(false);
    expect(runner.busyIn("pb")).toBe(true);
    expect(runner.running).toBe(false);
  });

  it("a Run on a project that already has its own run is refused; another project's start goes on", async () => {
    const start = vi.spyOn(api.planRun, "start").mockResolvedValue(undefined as never);
    vi.spyOn(api.planRun, "state").mockImplementation(async (p) => view(p, true, "s-" + p));
    runner.focus("pa");
    await Promise.resolve();
    await Promise.resolve();
    channels[0].onmessage?.({ kind: "view", view: view("pa", true, "s-a") });
    const project = (id: string) => ({ id, name: id, path: "/tmp/" + id }) as import("$lib/api").Project;
    await runner.start(project("pa"), "plans/P.md", {} as never);
    expect(start).not.toHaveBeenCalled();
    await runner.start(project("pb"), "plans/P.md", {} as never);
    expect(start).toHaveBeenCalledTimes(1);
    expect(start.mock.calls[0][0]).toBe("pb");
    expect(runner.busyIn("pa") && runner.busyIn("pb")).toBe(true);
  });
});
