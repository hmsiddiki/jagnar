import { describe, expect, it, vi } from "vitest";
import { gateFeature, gateText, plainGate } from "./gate";

const signIn = vi.fn(async () => {});
vi.mock("$lib/stores/account.svelte", () => ({ account: { signIn } }));

describe("O1 (f) login gates in the window", () => {
  const raw =
    "Needs sign-in (agent): Sign in to your Jagnar account to use the agent chat. The account is free; the code editor works without it. From a terminal: jagnar-master login.";

  it("reads the core's refusal and says it in plain words", () => {
    expect(gateFeature(raw)).toBe("agent");
    expect(plainGate(raw)).toBe(gateText("agent"));
    expect(gateFeature(gateText("machines"))).toBe("machines");
    expect(gateFeature("Needs sign-in (voice): Sign in…")).toBe("voice");
    expect(gateFeature("Needs sign-in (tasks): Sign in…")).toBe("tasks");
    expect(plainGate("Needs sign-in (tasks): x")).toBe(gateText("tasks"));
    expect(gateFeature("Not signed in.")).toBeNull();
    expect(plainGate("The site could not be reached")).toBe("The site could not be reached");
  });

  it("asks once to sign in and signs This PC in on yes", async () => {
    const { gate } = await import("./stores/gate.svelte");
    const { confirmDialog } = await import("./stores/confirm.svelte");
    expect(gate.ask(new Error("Something else"))).toBe(false);
    expect(gate.ask("Needs sign-in (plans): x")).toBe(true);
    // A second refusal while the question is open does not ask again.
    expect(gate.ask("Needs sign-in (plans): x")).toBe(true);
    expect(confirmDialog.current?.title).toBe("Sign in to run plans");
    expect(confirmDialog.current?.okLabel).toBe("Sign in");
    confirmDialog.answer(true);
    await vi.waitFor(() => expect(signIn).toHaveBeenCalledWith(null));
    expect(confirmDialog.current).toBeNull();
  });
});
