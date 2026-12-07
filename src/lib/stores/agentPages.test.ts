import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn(async () => []) }));

import { api, type Session } from "$lib/api";
import { agent, readPage } from "./agent.svelte";
import { pageOf } from "./pageMock";

const session = (id: string, from: string | null = null): Session =>
  ({
    id,
    project_id: "p1",
    title: "A chat",
    agent: "claude-code",
    model: "sonnet",
    mode: "default",
    status: "idle",
    agent_session_id: null,
    input_tokens: 0,
    output_tokens: 0,
    cache_read_tokens: 0,
    cost_usd: 0,
    duration_ms: 0,
    created_at: 1,
    updated_at: 1,
    continues_from: from,
  }) as Session;

const said = (text: string) => JSON.stringify({ type: "assistant", message: { content: [{ type: "text", text }] } });
/** Session id → its lines on the master. */
let core: Record<string, string[]>;
let sessions: Session[];
let asked: { id: string; before?: number; from?: number }[];

beforeEach(() => {
  core = { s1: Array.from({ length: 700 }, (_, i) => said(`one ${i}`)) };
  sessions = [session("s1")];
  asked = [];
  vi.spyOn(api.agent, "sessions").mockImplementation(async () => sessions);
  vi.spyOn(api.agent, "events").mockImplementation(async () => {
    throw new Error("the whole chat is never read");
  });
  vi.spyOn(api.agent, "page").mockImplementation(async (id, at = {}) => {
    asked.push({ id, before: at.before, from: at.from });
    return pageOf(core[id] ?? [], at);
  });
});

afterEach(() => {
  vi.restoreAllMocks();
});

const texts = () => agent.items.filter((i) => i.kind === "text").map((i) => (i as { text: string }).text);

describe("a long chat is read in parts (PLAN-LIVE-VIEW step 2)", () => {
  it("opens with its end and reads the parts above it when asked, ids in line order", async () => {
    await agent.loadProject("p1");
    await agent.select("s1");
    expect(texts()).toHaveLength(300);
    expect(texts()[0]).toBe("one 400");
    expect(texts()[299]).toBe("one 699");
    expect(agent.olderLeft).toBe(true);
    await agent.loadOlder();
    expect(asked.at(-1)).toMatchObject({ id: "s1", before: 400 });
    expect(texts()).toHaveLength(600);
    expect(texts()[0]).toBe("one 100");
    expect(new Set(agent.items.map((i) => i.id)).size).toBe(600);
    await agent.loadOlder(true);
    expect(texts()).toHaveLength(700);
    expect(texts()[0]).toBe("one 0");
    expect(agent.olderLeft).toBe(false);
  });

  it("a handed-over chat opens with its newest session and the one before shows above it", async () => {
    core.s2 = [said("two 0"), said("two 1")];
    sessions = [session("s2", "s1"), session("s1")];
    await agent.loadProject("p1");
    await agent.select("s2");
    // The new session is short: the end of the earlier one is read at once, marked read only.
    expect(texts().slice(-2)).toEqual(["two 0", "two 1"]);
    expect(texts()).toHaveLength(302);
    expect(agent.items[0]).toMatchObject({ older: true });
    expect(agent.items[0].id.startsWith("p0:")).toBe(true);
    expect(agent.olderLeft).toBe(true);
  });

  it("a turn's end read again keeps the earlier parts read and reads only from where the chat was opened", async () => {
    await agent.loadProject("p1");
    await agent.select("s1");
    await agent.loadOlder();
    core.s1.push(said("one 700"));
    agent.busy = true;
    sessions = [{ ...session("s1"), status: "idle" }];
    await agent.refreshSessions();
    expect(asked.at(-1)).toEqual({ id: "s1", before: undefined, from: 400 });
    expect(texts()).toHaveLength(601);
    expect(texts()[0]).toBe("one 100");
    expect(texts().at(-1)).toBe("one 700");
  });

  it("a master from before parts gives the whole chat", async () => {
    vi.spyOn(api.agent, "page").mockRejectedValue(
      new Error("This master does not know the command agent_session_page."),
    );
    vi.spyOn(api.agent, "events").mockResolvedValue(["a", "b", "c"]);
    vi.spyOn(api.agent, "times").mockResolvedValue([1, 2, 3]);
    expect(await readPage("s1")).toEqual({ lines: ["a", "b", "c"], times: [1, 2, 3], from: 0, total: 3 });
    expect(await readPage("s1", { from: 2 })).toEqual({ lines: ["c"], times: [3], from: 2, total: 3 });
  });
});
