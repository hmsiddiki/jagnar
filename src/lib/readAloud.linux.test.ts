import { describe, expect, it, vi } from "vitest";

// A Linux window with no speech of its own (WebKitGTK): This PC's core reads with the system's speech.
const calls: { cmd: string; args?: unknown; done: () => void; fail: (e: string) => void }[] = [];
vi.mock("$lib/platform.svelte", () => ({ platform: { os: "linux" } }));
vi.mock("$lib/remote", () => ({
  callThisPc: (cmd: string, args?: unknown) =>
    new Promise<void>((done, fail) => calls.push({ cmd, args, done, fail })),
}));

const { readAloud } = await import("./readAloud.svelte");

describe("the chat's speaker on Linux (step 56)", () => {
  it("is offered without window speech and reads the plain words through This PC's core", async () => {
    expect(readAloud.available).toBe(true);
    readAloud.toggle("## Done\n\nAll **good**.");
    expect(readAloud.speaking).toBe(true);
    expect(calls[0]).toMatchObject({ cmd: "voice_read", args: { parts: ["Done", "All good."] } });
    calls[0].done();
    await Promise.resolve();
    await Promise.resolve();
    expect(readAloud.speaking).toBe(false);
  });

  it("stops the core's reading when pressed again", () => {
    readAloud.toggle("Long answer.");
    readAloud.toggle("again");
    expect(readAloud.speaking).toBe(false);
    expect(calls.at(-1)?.cmd).toBe("voice_read_stop");
  });

  it("says why when the system has no speech", async () => {
    readAloud.toggle("Hello.");
    calls.at(-1)?.fail("This computer has no speech: install speech-dispatcher (spd-say) to hear answers.");
    await new Promise((r) => setTimeout(r, 0));
    expect(readAloud.speaking).toBe(false);
    expect(readAloud.error).toMatch(/speech-dispatcher/);
  });
});
