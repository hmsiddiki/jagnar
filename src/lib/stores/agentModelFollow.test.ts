import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn(async () => []) }));

const kept = new Map<string, string>();
vi.stubGlobal("localStorage", {
  getItem: (k: string) => kept.get(k) ?? null,
  setItem: (k: string, v: string) => void kept.set(k, v),
  removeItem: (k: string) => void kept.delete(k),
  clear: () => kept.clear(),
});

const { agent } = await import("./agent.svelte");
const { settings } = await import("./settings.svelte");

// The store's own effect calls followDefaultModel when the settings default changes (effects do not run in this test
// environment), so the rule is checked through that call, with the settings changed as the master's watch does.
function defaultChangedTo(model: string) {
  const id = settings.value.agent;
  settings.setAgent(id, { model });
  agent.followDefaultModel(id, settings.agent(id).model);
}

describe("a chat's model follows the settings default (F56)", () => {
  it("moves with the default while nobody chose it, and stays once picked by hand", () => {
    agent.newSession();
    defaultChangedTo("model-a");
    expect(agent.model).toBe("model-a");
    defaultChangedTo("model-b");
    expect(agent.model).toBe("model-b");

    // Picked by hand: the default no longer moves it.
    agent.pickModel("model-mine");
    defaultChangedTo("model-c");
    expect(agent.model).toBe("model-mine");

    // A new chat starts from the default again, and follows it.
    agent.newSession();
    expect(agent.model).toBe("model-c");
    defaultChangedTo("model-d");
    expect(agent.model).toBe("model-d");
  });

  it("leaves a chat of its own agent's other model, and an opened session, alone", () => {
    agent.newSession();
    agent.followDefaultModel("some-other-agent", "model-x");
    expect(agent.model).not.toBe("model-x");
    agent.selectedId = "s1";
    defaultChangedTo("model-e");
    expect(agent.model).not.toBe("model-e");
    agent.selectedId = null;
  });
});
