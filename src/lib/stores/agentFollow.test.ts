import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn(async () => []) }));

import { invoke } from "@tauri-apps/api/core";
import { api, type AgentEvent, type Session } from "$lib/api";
import { linkEnded, THIS_PC } from "$lib/remote";
import { agent } from "./agent.svelte";
import { pageOf } from "./pageMock";

const session = (id: string, status = "idle"): Session =>
  ({
    id,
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
    continues_from: null,
  }) as Session;

const said = (text: string) => JSON.stringify({ type: "assistant", message: { content: [{ type: "text", text }] } });
const asked = (text: string) => JSON.stringify({ type: "jagnar_user", text });

/** The master's side: the chat's stored lines and who watches it, by watch name. */
let lines: string[];
let watches: { id: string; key: string; at: { from?: number; limit?: number }; on: (e: AgentEvent) => void }[];

beforeEach(() => {
  lines = Array.from({ length: 20 }, (_, i) => said(`old ${i}`));
  watches = [];
  vi.spyOn(api.agent, "sessions").mockImplementation(async () => [session("s1")]);
  vi.spyOn(api.agent, "page").mockImplementation(async (_id, at = {}) => pageOf(lines, at));
  vi.spyOn(api.agent, "watch").mockImplementation(async (id, key, at, on) => {
    watches.push({ id, key, at, on });
    return { ...pageOf(lines, at), session: session(id) };
  });
  vi.mocked(invoke).mockClear();
});

afterEach(() => {
  agent.newSession();
  vi.restoreAllMocks();
});

const texts = () =>
  agent.items.filter((i) => i.kind === "text" || i.kind === "user").map((i) => (i as { text: string }).text);
/** A line written on the master: stored, and told to every watch. */
const written = (line: string) => {
  lines.push(line);
  for (const w of watches) w.on({ kind: "line", line });
};
const unwatched = () =>
  vi
    .mocked(invoke)
    .mock.calls.filter(([cmd, a]) => cmd === "remote_call" && (a as { cmd: string }).cmd === "agent_unwatch")
    .map(([, a]) => (a as { args: { sessionId: string; watchId: string } }).args);

describe("the window follows the chat it shows (PLAN-LIVE-VIEW step 3)", () => {
  it("shows lines of a turn it did not start, as they come", async () => {
    await agent.loadProject("p1");
    await agent.select("s1");
    expect(watches).toHaveLength(1);
    expect(texts().at(-1)).toBe("old 19");
    written(asked("From the phone"));
    written(said("Answer to the phone"));
    expect(texts().slice(-2)).toEqual(["From the phone", "Answer to the phone"]);
  });

  it("events that came while its part was read are shown once, after it", async () => {
    let release!: () => void;
    vi.mocked(api.agent.watch).mockImplementation(async (id, key, at, on) => {
      watches.push({ id, key, at, on });
      const page = pageOf(lines, at);
      // A line stored and told between the watch and the read: in the part and on the stream.
      on({ kind: "line", line: lines[lines.length - 1] });
      on({ kind: "line", line: said("after the read") });
      await new Promise<void>((r) => (release = r));
      return { ...page, session: session(id) };
    });
    await agent.loadProject("p1");
    const opening = agent.select("s1");
    await vi.waitFor(() => expect(release).toBeTypeOf("function"));
    release();
    await opening;
    expect(texts().slice(-2)).toEqual(["old 19", "after the read"]);
  });

  it("takes the chat up again from where it was opened when the link comes back", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval"] });
    try {
      await agent.loadProject("p1");
      await agent.select("s1");
      const pageAsked = vi.mocked(api.agent.page).mock.calls.length;
      linkEnded(THIS_PC);
      // Written while the link was down: no watch heard it.
      lines.push(said("while away"));
      await vi.advanceTimersByTimeAsync(1600);
      expect(watches).toHaveLength(2);
      expect(watches[1].at).toEqual({ from: 0 });
      expect(texts().at(-1)).toBe("while away");
      expect(texts().filter((t) => t === "old 19")).toHaveLength(1);
      // The follow read the lines: no page read besides it.
      expect(vi.mocked(api.agent.page).mock.calls.length).toBe(pageAsked);
      written(said("live again"));
      expect(texts().at(-1)).toBe("live again");
    } finally {
      vi.useRealTimers();
    }
  });

  it("its own turn shows each event once, though the watch hears them too", async () => {
    await agent.loadProject("p1");
    await agent.select("s1");
    const key = watches[0].key;
    vi.spyOn(api.agent, "start").mockImplementation(async (_p, sid, prompt, _m, _mo, _b, _e, onEvent, ...rest) => {
      // The master leaves the sender's watch out for the message itself.
      expect(rest.at(-1)).toBe(key);
      lines.push(asked(prompt));
      const answer = said("My answer");
      lines.push(answer);
      // The watch hears an event before the turn's own stream does.
      watches[0].on({ kind: "line", line: answer });
      onEvent({ kind: "line", line: answer });
      return session(sid ?? "s1", "running");
    });
    await agent.send("p1", "My question", "", "", { noHold: true });
    expect(texts().slice(-2)).toEqual(["My question", "My answer"]);
  });

  it("a turn run elsewhere ends without the chat being read again", async () => {
    vi.mocked(api.agent.sessions).mockImplementation(async () => [session("s1", "running")]);
    await agent.loadProject("p1");
    await agent.select("s1");
    const pageAsked = vi.mocked(api.agent.page).mock.calls.length;
    written(said("done elsewhere"));
    vi.mocked(api.agent.sessions).mockImplementation(async () => [session("s1")]);
    await agent.refreshSessions();
    expect(agent.selected?.status).toBe("idle");
    expect(vi.mocked(api.agent.page).mock.calls.length).toBe(pageAsked);
    expect(texts().at(-1)).toBe("done elsewhere");
  });

  it("stops following when it leaves the chat", async () => {
    await agent.loadProject("p1");
    await agent.select("s1");
    const key = watches[0].key;
    agent.newSession();
    expect(unwatched()).toEqual([{ sessionId: "s1", watchId: key }]);
    written(said("not shown"));
    expect(agent.items).toEqual([]);
  });

  it("an older master without named watches is read as before", async () => {
    vi.mocked(api.agent.watch).mockImplementation(async () => ({ session: session("s1"), lines }) as never);
    await agent.loadProject("p1");
    await agent.select("s1");
    expect(texts().at(-1)).toBe("old 19");
    expect(api.agent.page).toHaveBeenCalled();
  });
});

describe("a chat handed over elsewhere goes on in its newest session (step 58)", () => {
  const s2 = { ...session("s2"), continues_from: "s1" } as Session;

  it("opening the closed session shows the chat in the session it goes on in", async () => {
    vi.mocked(api.agent.watch).mockImplementation(async (id, key, at, on) => {
      watches.push({ id, key, at, on });
      return { ...pageOf(lines, at), session: session(id), ...(id === "s1" ? { continuedBy: s2 } : {}) };
    });
    await agent.loadProject("p1");
    await agent.select("s1");
    expect(agent.selectedId).toBe("s2");
    expect(watches.map((w) => w.id)).toEqual(["s1", "s2"]);
    expect(unwatched().map((a) => a.sessionId)).toContain("s1");
  });

  it("a chat handed over while the link was down moves there when the link is back", async () => {
    vi.useFakeTimers({ toFake: ["setTimeout", "setInterval"] });
    try {
      await agent.loadProject("p1");
      await agent.select("s1");
      linkEnded(THIS_PC);
      vi.mocked(api.agent.watch).mockImplementation(async (id, key, at, on) => {
        watches.push({ id, key, at, on });
        return { ...pageOf(lines, at), session: session(id), ...(id === "s1" ? { continuedBy: s2 } : {}) };
      });
      await vi.advanceTimersByTimeAsync(1600);
      expect(agent.selectedId).toBe("s2");
      expect(watches.at(-1)?.id).toBe("s2");
    } finally {
      vi.useRealTimers();
    }
  });

  it("a message the master sent on to the newer session moves the chat there", async () => {
    await agent.loadProject("p1");
    await agent.select("s1");
    vi.spyOn(api.agent, "start").mockImplementation(async () => ({ ...s2, status: "running" }) as Session);
    await agent.send("p1", "Go on", "", "", { noHold: true });
    expect(agent.selectedId).toBe("s2");
    expect(watches.at(-1)?.id).toBe("s2");
  });
});

describe("the window only shows the master's handover (step 60)", () => {
  const s2 = { ...session("s2"), continues_from: "s1" } as Session;

  it("shows an offer the master makes when the chat opens, and Not now goes to the master", async () => {
    vi.mocked(api.agent.watch).mockImplementation(async (id, key, at, on) => {
      watches.push({ id, key, at, on });
      return { ...pageOf(lines, at), session: session(id), handover: { from: id, stage: "offer", context: 160_000 } };
    });
    const notNow = vi.spyOn(api.agent, "handoverNotNow").mockResolvedValue();
    await agent.loadProject("p1");
    await agent.select("s1");
    expect(agent.offer).toBe(true);
    agent.notNow();
    expect(agent.offer).toBe(false);
    expect(notNow).toHaveBeenCalledWith("s1");
  });

  it("Hand over now asks the master and shows its stages; the chat moves when the new session takes over", async () => {
    const asked = vi.spyOn(api.agent, "handover").mockResolvedValue();
    const start = vi.spyOn(api.agent, "start");
    await agent.loadProject("p1");
    await agent.select("s1");
    await agent.handOver();
    expect(asked).toHaveBeenCalledWith("s1", false);
    expect(start).not.toHaveBeenCalled();
    expect(agent.handover?.stage).toBe("asking");
    watches[0].on({ kind: "handover", handover: { from: "s1", stage: "asking", held: ["From the phone"] } });
    expect(agent.handover?.queued).toEqual(["From the phone"]);
    // The old session's turn that wrote the note ends: the window starts nothing itself.
    watches[0].on({ kind: "session", session: session("s1", "idle") });
    expect(start).not.toHaveBeenCalled();
    vi.mocked(api.agent.sessions).mockImplementation(async () => [session("s1"), s2]);
    watches[0].on({ kind: "session", session: s2 });
    await vi.waitFor(() => expect(agent.selectedId).toBe("s2"));
    expect(agent.handover).toBeNull();
  });

  it("a starred chat's kept note goes to the master with the owner's message", async () => {
    vi.mocked(api.agent.watch).mockImplementation(async (id, key, at, on) => {
      watches.push({ id, key, at, on });
      return {
        ...pageOf(lines, at),
        session: session(id),
        handover: { from: id, stage: "noted", note: "Handover note\n\nThe goal." },
      };
    });
    const take = vi.spyOn(api.agent, "handoverNote").mockResolvedValue();
    await agent.loadProject("p1");
    await agent.select("s1");
    expect(agent.reopened?.note).toBe("Handover note\n\nThe goal.");
    agent.editReopenNote("Handover note\n\nThe goal, edited.");
    await agent.send("p1", "Go on with the totals");
    expect(take).toHaveBeenCalledWith("s1", "Handover note\n\nThe goal, edited.", "Go on with the totals");
  });

  it("a failed handover says why and the chat stays as it was", async () => {
    await agent.loadProject("p1");
    await agent.select("s1");
    watches[0].on({ kind: "handover", handover: { from: "s1", stage: "failed", error: "No agent." } });
    expect(agent.handover).toBeNull();
    expect(agent.error).toBe("No agent.");
    expect(agent.selectedId).toBe("s1");
  });
});
