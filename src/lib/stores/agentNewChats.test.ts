import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn(async () => []) }));

import { api, type Session } from "$lib/api";
import { agent } from "./agent.svelte";

const session = (id: string): Session => ({
  id,
  project_id: "p1",
  title: "Read greet.sh",
  agent: "claude-code",
  model: "sonnet",
  mode: "auto",
  status: "idle",
  agent_session_id: null,
  input_tokens: 0,
  output_tokens: 0,
  cache_read_tokens: 0,
  cost_usd: 0,
  duration_ms: 0,
  created_at: 1,
  updated_at: 1,
});

afterEach(() => {
  vi.useRealTimers();
  vi.restoreAllMocks();
});

describe("a chat started elsewhere (the phone, the voice, another window)", () => {
  // STABLE-FLOWS 0.1.86 (Mac): a chat started through the master never showed in the window's list, which was read
  // again only while one of its own chats was working.
  it("shows in the chat list within the window's 20 s read, with nothing working here", async () => {
    vi.useFakeTimers();
    let core: Session[] = [];
    vi.spyOn(api.agent, "sessions").mockImplementation(async () => core);
    await agent.loadProject("p1");
    expect(agent.sessions).toEqual([]);
    core = [session("elsewhere")];
    await vi.advanceTimersByTimeAsync(20_000);
    expect(agent.sessions.map((s) => s.id)).toEqual(["elsewhere"]);
  });
});
