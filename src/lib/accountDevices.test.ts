/** PLAN-ACCOUNT-DEVICES 5: your devices flat after This PC, paired-only machines under "Other people's machines". */
import { describe, expect, it } from "vitest";
import { deviceState, isAccountEntry, machineGroups, type AccountDevice } from "./accountDevices";

const dev = (id: string, name: string, machine: string, more: Partial<AccountDevice> = {}): AccountDevice => ({
  id,
  name,
  system: "Linux",
  kind: "desktop",
  version: "0.1.117",
  machine,
  seen: 0,
  signedIn: 0,
  online: false,
  this: false,
  ...more,
});

const row = (id: string, depth = 1, machineId?: string) => ({ m: { id, machineId }, depth });

describe("machineGroups", () => {
  const devices = [
    dev("s-1", "Test PC", "m-pc", { this: true }),
    dev("s-2", "Test Mac", "m-mac", { server: "p-mac" }),
    dev("s-3", "Test Laptop", "m-lap"),
  ];

  it("lists your devices without This PC, in the master's order", () => {
    const g = machineGroups(devices, []);
    expect(g.yours.map((d) => d.id)).toEqual(["s-2", "s-3"]);
  });

  it("moves a paired machine that is one of yours out of the other group", () => {
    const tree = [row("p-mac"), row("friend", 1, "m-friend"), row("lap2", 1, "m-lap"), row("vps")];
    const g = machineGroups(devices, tree);
    expect(g.others.map((r) => r.m.id)).toEqual(["friend", "vps"]);
  });

  it("knows a machine by the machine id its hello said", () => {
    const tree = [row("x1"), row("x2")];
    const g = machineGroups(devices, tree, (k) => (k === "x1" ? "m-lap" : "m-elsewhere"));
    expect(g.others.map((r) => r.m.id)).toEqual(["x2"]);
  });

  it("keeps machines reached through one of yours, one level up", () => {
    const tree = [row("p-mac"), row("p-mac/vps", 2), row("p-mac/vps/db", 3), row("friend"), row("friend/box", 2)];
    const g = machineGroups(devices, tree);
    expect(g.others.map((r) => [r.m.id, r.depth])).toEqual([
      ["p-mac/vps", 1],
      ["p-mac/vps/db", 2],
      ["friend", 1],
      ["friend/box", 2],
    ]);
  });

  it("puts every paired machine in the other group when no devices are yours (signed out)", () => {
    const tree = [row("p-mac", 1, "m-mac"), row("vps")];
    const g = machineGroups([], tree);
    expect(g.yours).toEqual([]);
    expect(g.others).toHaveLength(2);
  });

  it("shows a device-key entry only as its device's row, and never under other people's machines", () => {
    const keyed = { m: { id: "account-s-3", target: "account" }, depth: 1 };
    const withEntry = [devices[0], devices[1], { ...devices[2], server: "account-s-3" }];
    const g = machineGroups(withEntry, [keyed, row("vps")]);
    expect(g.yours.map((d) => d.server)).toEqual(["p-mac", "account-s-3"]);
    expect(g.others.map((r) => r.m.id)).toEqual(["vps"]);
    // Left over from a device that is no longer yours (or signed out): not shown at all.
    expect(machineGroups([], [keyed, row("vps")]).others.map((r) => r.m.id)).toEqual(["vps"]);
  });
});

describe("isAccountEntry", () => {
  it("knows the entries kept for your devices by their keys", () => {
    expect(isAccountEntry({ id: "account-s-3", target: "account" })).toBe(true);
    expect(isAccountEntry({ id: "p-mac", target: "relay" })).toBe(false);
    expect(isAccountEntry({ id: "vps", target: "root@vps.test" })).toBe(false);
    expect(isAccountEntry({ id: "x" })).toBe(false);
  });
});

describe("deviceState", () => {
  it("says connected, online or last seen", () => {
    expect(deviceState(dev("a", "A", "m"), { state: "on", direct: true })).toEqual({
      dot: "on",
      text: "connected · direct",
    });
    expect(deviceState(dev("a", "A", "m"), { state: "connecting" }).dot).toBe("connecting");
    expect(deviceState(dev("a", "A", "m", { online: true }), { state: "off" })).toEqual({
      dot: "online",
      text: "online",
    });
    expect(deviceState(dev("a", "A", "m")).text).toBe("not seen yet");
    const away = deviceState(dev("a", "A", "m", { seen: 1_800_000_000 }));
    expect(away.dot).toBe("off");
    expect(away.text.startsWith("last seen ")).toBe(true);
  });
});
