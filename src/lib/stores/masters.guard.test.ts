/**
 * PLAN-ACCOUNT-DEVICES 18: a guarded machine answers "code needed" until the window sends the code from the
 * authenticator app with its connect; it waits for the code (no tries by itself), and a right code opens it.
 */
import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
const handlers: Record<string, (e: { payload: { id: string } }) => void> = {};
vi.mock("@tauri-apps/api/event", () => ({
  listen: vi.fn(async (name: string, fn: (e: { payload: { id: string } }) => void) => {
    handlers[name] = fn;
    return () => {};
  }),
}));
vi.mock("@tauri-apps/api/webviewWindow", () => ({ getCurrentWebviewWindow: () => ({ listen: async () => {} }) }));
vi.stubGlobal("localStorage", { getItem: () => null, setItem: () => {}, removeItem: () => {}, clear: () => {} });
vi.stubGlobal("document", { activeElement: null });

const machines = {
  show: vi.fn(async (_m: string | null) => {}),
  showOffline: vi.fn(async (_m: string, _e: string) => {}),
};
vi.mock("./machines", () => machines);

const { invoke } = await import("@tauri-apps/api/core");
const { masters, LOST_FOR, retryWait } = await import("./masters.svelte");
const { settings } = await import("./settings.svelte");
const { switcher } = await import("./switcher.svelte");
const { showMachine, shownMachine } = await import("$lib/remote");

let reachable = true;
let guarded = false;
const sent: Record<string, unknown>[] = [];

beforeEach(async () => {
  vi.useFakeTimers();
  reachable = true;
  guarded = false;
  sent.length = 0;
  switcher.held = null;
  settings.set("masters", [
    { id: "vps", name: "VPS", target: "root@vps", program: "jagnar-master", identity: "", autoConnect: false },
  ]);
  vi.mocked(invoke).mockReset();
  vi.mocked(invoke).mockImplementation((async (cmd: string, args?: Record<string, unknown>) => {
    if (cmd === "remote_connect") {
      if (!reachable) throw "Connection refused.";
      sent.push(args ?? {});
      if (guarded && args?.guardCode !== "123456")
        throw args?.guardCode ? "guard: code needed: The code is not right." : "guard: code needed: asks for the code.";
      return { name: "Jagnar master", version: "0", os: "linux", arch: "x86_64", host: "vps", dataDir: "/d" };
    }
    // M5c part 2: This PC's master connects This PC's servers; shown here as the app's own connect was.
    const a = args as { master?: string; cmd?: string; args?: Record<string, unknown> } | undefined;
    if (cmd === "remote_call" && a?.master === "this-computer" && /^remote_(connect|disconnect)$/.test(a.cmd ?? ""))
      return invoke(a.cmd!, a.args);
    if (cmd === "remote_call")
      return /list|sessions|status|runs|active/.test((args as { cmd: string }).cmd) ? [] : null;
    return null;
  }) as never);
  await masters.connect(masters.list[0]);
  showMachine("vps");
  switcher.shown = "vps";
  machines.show.mockClear();
  machines.showOffline.mockClear();
});

afterEach(() => {
  vi.useRealTimers();
});

describe("a guarded machine", () => {
  it("waits for the code, and a right code opens it", async () => {
    guarded = true;
    reachable = false;
    handlers["remote-closed"]({ payload: { id: "vps" } });
    reachable = true;
    expect(await masters.retryNow()).toBe(false);
    // No tries by itself: the not connected screen with the code box.
    expect(machines.showOffline).toHaveBeenCalledWith("vps", expect.stringContaining("guard: code needed"));
    expect(switcher.held?.error).toContain("guard: code needed");
    expect(await masters.retryNow("111111")).toBe(false);
    expect(switcher.held?.error).toContain("not right");
    expect(await masters.retryNow("123456")).toBe(true);
    expect(sent.at(-1)).toMatchObject({ id: "vps", guardCode: "123456" });
    expect(masters.statusOf("vps").state).toBe("on");
  });

  it("an ordinary connect sends no code", async () => {
    await masters.connect(masters.list[0]);
    expect(sent.every((a) => !("guardCode" in a))).toBe(true);
  });
});
