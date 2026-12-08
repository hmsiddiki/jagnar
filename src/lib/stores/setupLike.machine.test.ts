import { beforeEach, describe, expect, it, vi } from "vitest";

// O1-S: the set-up copies are the shown machine's account's; the offer shows until the machine answered it; copying
// goes to the shown machine and the window reads its settings again.
vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
const kept = new Map<string, string>();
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
const { setupLike, needsKey, copyLabel } = await import("./setupLike.svelte");
const { settings, parseSettings } = await import("./settings.svelte");

const nameOf = (c: unknown, args: unknown) => (c === "remote_call" ? (args as { cmd: string }).cmd : c);
const masterOf = (c: unknown, args: unknown) => (c === "remote_call" ? (args as { master: string }).master : null);
const copy = { file: "abc.qxs", name: "Office PC", system: "Windows", at: 5 };

beforeEach(() => {
  invoke.mockReset();
  invoke.mockResolvedValue(null);
  showMachine(null);
  settings.value = parseSettings(null);
});

describe("set up like my other device", () => {
  it("offers the account's other set-ups until the machine said no or copied one", async () => {
    invoke.mockImplementation((cmd, args) => Promise.resolve(nameOf(cmd, args) === "setup_copies" ? [copy] : null));
    await setupLike.load();
    expect(setupLike.copies).toEqual([copy]);
    expect(setupLike.offered).toBe(true);
    setupLike.no();
    expect(settings.value.setupOffer).toBe("no");
    expect(setupLike.offered, "No is kept: not offered again").toBe(false);
    expect(parseSettings(JSON.stringify({ setupOffer: "done" })).setupOffer).toBe("done");
    expect(parseSettings(JSON.stringify({ setupOffer: "x" })).setupOffer).toBe("");
  });

  it("a machine that is not signed in shows nothing and says nothing", async () => {
    invoke.mockImplementation(() => Promise.reject("Not signed in."));
    await setupLike.load();
    expect(setupLike.copies).toEqual([]);
    expect(setupLike.error).toBe("");
    expect(setupLike.offered).toBe(false);
  });

  it("copies on the shown machine, then reads its settings again", async () => {
    invoke.mockImplementation((cmd, args) => {
      const n = nameOf(cmd, args);
      if (n === "setup_apply") return Promise.resolve({ settings: 7, keys: [], keyProblems: [] });
      if (n === "settings_get") return Promise.resolve({ setupOffer: "done" });
      return Promise.resolve(null);
    });
    showMachine("mac");
    const done = await setupLike.apply("abc.qxs", true, false);
    expect(done.settings).toBe(7);
    const call = invoke.mock.calls.find(([c, a]) => nameOf(c, a) === "setup_apply");
    expect(masterOf(call?.[0], call?.[1])).toBe("mac");
    expect((call?.[1] as { args: Record<string, unknown> }).args).toEqual({
      file: "abc.qxs",
      settings: true,
      keys: false,
    });
    expect(invoke.mock.calls.some(([c, a]) => nameOf(c, a) === "settings_get")).toBe(true);
  });

  it("knows when the device needs the account's key first", () => {
    expect(needsKey("This device does not have your account's memory key yet.")).toBe(true);
    expect(needsKey("The site could not be reached")).toBe(false);
  });
});

describe("su1: the card stays until it is closed", () => {
  it("shows its summary after copying, though copying answered the offer", async () => {
    invoke.mockImplementation((cmd, args) => {
      const n = nameOf(cmd, args);
      if (n === "setup_copies") return Promise.resolve([copy]);
      if (n === "setup_apply") return Promise.resolve({ settings: 3, keys: [], keyProblems: [] });
      if (n === "settings_get") return Promise.resolve({ setupOffer: "done" });
      return Promise.resolve(null);
    });
    setupLike.close();
    await setupLike.load();
    expect(setupLike.card).toBe(true);
    await setupLike.apply("abc.qxs", true, false);
    expect(setupLike.offered, "copying answered the offer").toBe(false);
    expect(setupLike.card, "the summary still shows").toBe(true);
    setupLike.close();
    expect(setupLike.card).toBe(false);
  });
});

// STABLE-FLOWS 0.1.86 (Mac): a copy whose sign-in is gone was listed twice as "A device"; its date tells them apart.
describe("copyLabel", () => {
  it("names a copy by its device, or by its date when the account lists it without a name", () => {
    expect(copyLabel({ name: "Office PC", at: 5 })).toBe("Office PC");
    const a = copyLabel({ name: "", at: Date.UTC(2026, 11, 1, 12) / 1000 });
    const b = copyLabel({ name: "", at: Date.UTC(2026, 10, 20, 12) / 1000 });
    expect(a).toContain("2026");
    expect(a).not.toBe(b);
    const sameDay = copyLabel({ name: "", at: Date.UTC(2026, 11, 1, 12, 6) / 1000 });
    expect(sameDay, "six minutes apart on the same day").not.toBe(a);
    expect(copyLabel({ name: "", at: 0 })).toBe("A device");
  });
});
