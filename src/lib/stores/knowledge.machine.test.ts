import { beforeEach, describe, expect, it, vi } from "vitest";

// O1-K: the window shows the shown machine's knowledge release; nothing is kept in the window and nothing asks a Yes.
vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
const kept = new Map<string, string>([["jagnar.knowledge.v1", "{}"]]);
vi.stubGlobal("localStorage", {
  getItem: (k: string) => kept.get(k) ?? null,
  setItem: (k: string, v: string) => void kept.set(k, v),
  removeItem: (k: string) => void kept.delete(k),
  clear: () => kept.clear(),
});

const { invoke: rawInvoke } = await import("@tauri-apps/api/core");
const invoke = vi.mocked(rawInvoke);
const { thisPcAsPlainCommands } = await import("$lib/testing/thisPc");
thisPcAsPlainCommands(invoke);
const { showMachine } = await import("$lib/remote");
const { knowledge } = await import("./knowledge.svelte");
const { guides } = await import("./guides.svelte");
const { FREE_PROVIDERS, LOCAL_MODELS } = await import("$lib/agents/guides");

const nameOf = (c: unknown, args: unknown) => (c === "remote_call" ? (args as { cmd: string }).cmd : c);
const masterOf = (c: unknown, args: unknown) => (c === "remote_call" ? (args as { master: string }).master : null);
const state = {
  release: {
    version: 3,
    published: "2026-11-30",
    note: "",
    parts: {
      freeProviders: {
        checkedOn: "2026-11-29",
        items: [{ id: "groq", name: "Groq", how: "key", url: "https://console.groq.com/keys", note: "" }],
      },
      localModels: { items: [{ name: "small:1b", role: "coder", sizeGb: 1, thinking: false, note: "" }] },
      modelNotes: { items: [{ model: "openrouter/x", tools: "unreliable" }] },
    },
    skipped: [],
  },
  checkedAt: 5,
  error: "",
};

beforeEach(() => {
  invoke.mockReset();
  showMachine(null);
});

describe("the shown machine's knowledge", () => {
  it("drops what windows kept before and uses the shipped lists without a release", async () => {
    expect(kept.has("jagnar.knowledge.v1")).toBe(false);
    invoke.mockImplementation(() => Promise.reject("Unknown command: knowledge_state"));
    await knowledge.load();
    expect(knowledge.release).toBeNull();
    expect(knowledge.freeProviders).toEqual(FREE_PROVIDERS);
    expect(guides.catalogue).toEqual(LOCAL_MODELS);
    expect(knowledge.error).toBe("");
  });

  it("reads the shown machine's release: its lists, local models and model notes", async () => {
    invoke.mockImplementation((c, a) => Promise.resolve(nameOf(c, a) === "knowledge_state" ? state : null));
    showMachine("mac");
    await knowledge.load();
    const call = invoke.mock.calls.find(([c, a]) => nameOf(c, a) === "knowledge_state");
    expect(masterOf(call?.[0], call?.[1])).toBe("mac");
    expect(knowledge.release?.version).toBe(3);
    expect(knowledge.freeProviders.map((f) => f.id)).toEqual(["groq"]);
    expect(knowledge.freeProvidersCheckedOn).toBe("2026-11-29");
    expect(guides.catalogue.map((m) => m.name)).toEqual(["small:1b"]);
    expect(knowledge.noteFor("openrouter/x")?.tools).toBe("unreliable");
  });

  it("looks now on the shown machine and shows what it found", async () => {
    invoke.mockImplementation((c, a) => Promise.resolve(nameOf(c, a) === "knowledge_check" ? state : null));
    await knowledge.check();
    expect(invoke.mock.calls.some(([c, a]) => nameOf(c, a) === "knowledge_check")).toBe(true);
    expect(knowledge.release?.version).toBe(3);
    expect(knowledge.checking).toBe(false);
  });
});
