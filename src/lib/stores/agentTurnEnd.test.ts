import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn(async () => []) }));

import { api, type Session } from "$lib/api";
import { agent } from "./agent.svelte";
import { pageOf } from "./pageMock";

const session = (status: Session["status"]): Session => ({
  id: "s1",
  project_id: "p1",
  title: "A chat",
  agent: "claude-code",
  model: "sonnet",
  mode: "default",
  status,
  agent_session_id: null,
  input_tokens: 0,
  output_tokens: 0,
  cache_read_tokens: 0,
  cost_usd: 0,
  duration_ms: 0,
  created_at: 1,
  updated_at: 1,
});

const asked = JSON.stringify({ type: "jagnar_user", text: "Fix the bug" });
const answer = JSON.stringify({ type: "assistant", message: { content: [{ type: "text", text: "Fixed it." }] } });

/** The core's side: what it has for the chat now. */
let core: { status: Session["status"]; lines: string[] };

beforeEach(() => {
  core = { status: "running", lines: [asked] };
  vi.spyOn(api.agent, "sessions").mockImplementation(async () => [session(core.status)]);
  vi.spyOn(api.agent, "events").mockImplementation(async () => [...core.lines]);
  vi.spyOn(api.agent, "times").mockImplementation(async () => core.lines.map(() => 0));
  vi.spyOn(api.agent, "page").mockImplementation(async (_id, at) => pageOf(core.lines, at));
});

afterEach(() => {
  vi.restoreAllMocks();
  vi.unstubAllGlobals();
  agent.busy = false;
});

const texts = () => agent.items.filter((i) => i.kind === "text").map((i) => (i as { text: string }).text);

describe("a chat whose turn ended while the window missed it (release blocker 2026-12-06)", () => {
  it("stops showing it working and shows the final answer once the core says the turn is over", async () => {
    await agent.loadProject("p1");
    await agent.select("s1");
    // The window's turn was going when its event stream was lost (closed, reopened, reconnected).
    agent.busy = true;
    const ended = agent.turnsEnded;
    core = { status: "idle", lines: [asked, answer] };
    await agent.refreshSessions();
    expect(agent.selected?.status).toBe("idle");
    expect(agent.busy).toBe(false);
    expect(agent.turnsEnded).toBe(ended + 1);
    expect(texts()).toContain("Fixed it.");
  });

  it("a reopened window (nothing working in it) reads the answer in when the turn ends", async () => {
    await agent.loadProject("p1");
    await agent.select("s1");
    expect(texts()).toEqual([]);
    core = { status: "idle", lines: [asked, answer] };
    await agent.refreshSessions();
    expect(agent.busy).toBe(false);
    expect(texts()).toContain("Fixed it.");
  });

  it("keeps a message being sent as working (the core has not started its turn yet)", async () => {
    core = { status: "idle", lines: [asked, answer] };
    await agent.loadProject("p1");
    await agent.select("s1");
    let started!: (s: Session) => void;
    vi.spyOn(api.agent, "start").mockImplementation(() => new Promise<Session>((r) => (started = r)));
    const sending = agent.send("p1", "And the test");
    await vi.waitFor(() => expect(started).toBeTypeOf("function"));
    await agent.refreshSessions();
    expect(agent.busy).toBe(true);
    core = { status: "running", lines: [asked, answer] };
    started(session("running"));
    await sending;
    expect(agent.busy).toBe(true);
  });

  it("reads the chat's state again as soon as the window shows once more", async () => {
    const page = Object.assign(new EventTarget(), { visibilityState: "visible" });
    vi.stubGlobal("document", page);
    await agent.loadProject("p1");
    await agent.select("s1");
    agent.busy = true;
    core = { status: "idle", lines: [asked, answer] };
    page.dispatchEvent(new Event("visibilitychange"));
    await vi.waitFor(() => expect(agent.busy).toBe(false));
    expect(texts()).toContain("Fixed it.");
  });
});
