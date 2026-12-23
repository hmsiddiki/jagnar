import { describe, expect, it, vi, beforeEach } from "vitest";

// Migration M2: each machine keeps its own account; a browser sign-in begins and finishes on the machine, and only
// the browser part (account_wait) runs in this window.
const calls: string[] = [];
const answers: Record<string, unknown> = {};
const callOn = vi.fn(async (machine: string | null, cmd: string, args: Record<string, unknown>) => {
  calls.push(`${machine ?? "pc"} ${cmd}${args.code ? ` ${args.state}/${args.code}` : ""}`);
  const a = answers[`${machine ?? "pc"} ${cmd}`];
  if (a instanceof Error) throw a.message;
  return a;
});
const invoke = vi.fn(async (cmd: string, args?: Record<string, unknown>) => {
  calls.push(`window ${cmd}${args?.url ? ` ${args.url}` : ""}`);
  return "the-code";
});
vi.mock("$lib/remote", () => ({ callOn }));
vi.mock("@tauri-apps/api/core", () => ({ invoke }));
vi.mock("$lib/api", () => ({ errorText: String }));
const switcher = { shown: "vps" as string | null };
vi.mock("./switcher.svelte", () => ({ switcher }));

const { account } = await import("./account.svelte");
const owner = { site: "https://jagnar.com", user_id: "7", name: "Test Owner", email: "", via: "browser" };

beforeEach(() => {
  calls.length = 0;
  for (const k of Object.keys(answers)) delete answers[k];
});

describe("account per machine", () => {
  it("signs the shown machine in: begin and finish there, the browser here", async () => {
    answers["vps account_begin"] = { url: "https://jagnar.com/auth?x", state: "st" };
    answers["vps account_finish"] = owner;
    await account.signIn();
    expect(calls).toEqual([
      "vps account_begin",
      "window account_wait https://jagnar.com/auth?x",
      "vps account_finish st/the-code",
    ]);
    expect(account.account?.name).toBe("Test Owner");
    expect(account.waiting).toBe(false);
    switcher.shown = null;
    expect(account.account, "This PC has its own (none yet)").toBeNull();
    switcher.shown = "vps";
  });

  it("keeps a machine without a sign-in quiet, and shows other errors", async () => {
    answers["pc account_me"] = new Error("Not signed in.");
    await account.load(null);
    switcher.shown = null;
    expect(account.error).toBe("");
    answers["pc account_me"] = new Error("The site could not be reached: offline");
    await account.load(null);
    expect(account.error).toMatch(/could not be reached/);
    switcher.shown = "vps";
    expect(account.error).toBe("");
  });

  it("signs out on the machine it belongs to", async () => {
    await account.signOut("vps");
    expect(calls).toEqual(["vps account_sign_out"]);
    expect(account.accountOn("vps")).toBeNull();
  });
});

describe("your devices (O1-D)", () => {
  const pc = {
    id: "s-1",
    name: "Office PC",
    system: "Windows",
    kind: "desktop",
    version: "0.1.60",
    signed_in: 1,
    seen: 2,
    via: "browser",
    this: true,
  };
  const laptop = { ...pc, id: "s-2", name: "Laptop", system: "Linux", this: false };

  it("lists, renames and signs out devices through the shown machine's sign-in", async () => {
    answers["vps account_devices"] = [pc, laptop];
    await account.loadDevices();
    expect(account.devices.map((d) => d.name)).toEqual(["Office PC", "Laptop"]);
    switcher.shown = null;
    expect(account.devices, "This PC's own list").toEqual([]);
    switcher.shown = "vps";

    answers["vps account_device_rename"] = [pc, { ...laptop, name: "Zorin" }];
    expect(await account.renameDevice("s-2", " Zorin ")).toBe("");
    expect(account.devices[1].name).toBe("Zorin");
    expect(await account.renameDevice("s-2", "  "), "an empty name is not sent").toMatch(/name/);

    answers["vps account_device_rename"] = new Error("That device is not signed in any more.");
    expect(await account.renameDevice("s-9", "Gone")).toBe("That device is not signed in any more.");

    answers["vps account_device_sign_out"] = [pc];
    await account.signOutDevice("s-2");
    expect(account.devices.map((d) => d.id)).toEqual(["s-1"]);
    expect(account.devicesError).toBe("");
    expect(calls.filter((c) => c.startsWith("vps account_device_"))).toEqual([
      "vps account_device_rename",
      "vps account_device_rename",
      "vps account_device_sign_out",
    ]);
  });

  it("signed out on the website: the account and its list go, and it says why", async () => {
    answers["vps account_finish"] = owner;
    answers["vps account_begin"] = { url: "u", state: "st" };
    await account.signIn("vps");
    answers["vps account_devices"] = new Error("Signed out by the site: Authentication failed.");
    await account.loadDevices("vps");
    expect(account.accountOn("vps")).toBeNull();
    expect(account.devices).toEqual([]);
    expect(account.error).toMatch(/Signed out by the site/);
  });

  it("signing this machine out empties its list", async () => {
    answers["vps account_devices"] = [pc];
    await account.loadDevices("vps");
    await account.signOut("vps");
    expect(account.devices).toEqual([]);
  });
});

describe("two-step sign-in (account devices step 12)", () => {
  it("reads it per machine, and keeps an unknown answer quiet", async () => {
    answers["vps account_two_step"] = { on: true, backupLeft: 9, manage: "https://jagnar.com/account/two-step" };
    await account.loadTwoStep("vps");
    expect(account.twoStep).toEqual({ on: true, backupLeft: 9, manage: "https://jagnar.com/account/two-step" });
    switcher.shown = null;
    expect(account.twoStep, "This PC's account is asked on its own").toBeNull();
    switcher.shown = "vps";
    answers["vps account_two_step"] = new Error("The site's answer was not understood.");
    await account.loadTwoStep("vps");
    expect(account.twoStep).toBeNull();
    expect(account.error).toBe("");
    answers["vps account_two_step"] = { enabled: 1 };
    await account.loadTwoStep("vps");
    expect(account.twoStep, "an answer without on/off is not taken for off").toBeNull();
  });

  it("signed out on the website: the account goes and says why; signing out forgets the state", async () => {
    answers["vps account_finish"] = owner;
    answers["vps account_begin"] = { url: "u", state: "st" };
    await account.signIn("vps");
    answers["vps account_two_step"] = new Error("Signed out by the site: Authentication failed.");
    await account.loadTwoStep("vps");
    expect(account.accountOn("vps")).toBeNull();
    expect(account.error).toMatch(/Signed out by the site/);
    answers["vps account_two_step"] = { on: false, backupLeft: 0, manage: "https://jagnar.com/account/two-step" };
    await account.loadTwoStep("vps");
    expect(account.twoStep?.on).toBe(false);
    await account.signOut("vps");
    expect(account.twoStep).toBeNull();
  });
});
