/**
 * PLAN-ACCOUNT-DEVICES 5: your devices in one list, no pairing. This PC's master keeps the account's devices that are
 * yours (trusted by device key AND on the account's list, account_list.rs); the machine switcher shows them flat
 * under This PC, and the machines that are only paired go to a separate group, "Other people's machines".
 */

/** One of your devices, as This PC's master lists it (`account_list`, and `accountDevices` on `remote_watch`). */
export interface AccountDevice {
  /** The site's device id ("s-…", "p-…"). */
  id: string;
  name: string;
  system: string;
  /** "desktop", "server" or "phone". */
  kind: string;
  version: string;
  /** Its lasting machine id (the one its master's hello says). */
  machine: string;
  /** When the site last saw it, and when it signed in (unix seconds; 0 unknown). */
  seen: number;
  signedIn: number;
  /** Seen by the site in the last minutes. */
  online: boolean;
  /** This computer (always first). */
  this: boolean;
  /** The server entry on This PC that reaches it already (a pairing, or a link by device keys), if any. */
  server?: string;
}

/** The parts of a server entry used here (settings.svelte.ts MasterSettings). */
export interface MachineEntry {
  id: string;
  machineId?: string;
  target?: string;
}

/** A row of the switcher's machine tree (masters.svelte.ts TreeRow, the parts used here). */
export interface MachineRow<M extends MachineEntry = MachineEntry> {
  m: M;
  depth: number;
}

/**
 * An entry This PC's master keeps for one of your devices it reaches by the devices' own keys (target "account", no
 * pairing). It shows only as that device's row: one left over from a device no longer yours is not shown at all.
 */
export function isAccountEntry(m: MachineEntry): boolean {
  return m.target?.trim() === "account";
}

/**
 * Splits the switcher's list: your devices other than This PC (flat, as listed), and the rows left for "Other people's
 * machines". A row is one of your devices when a device names it as its server, or it is the same computer (its kept
 * machine id, or the one its hello said, `machineOf`). Machines reached through one of your devices stay in the other
 * group, one level less deep for each of yours above them. Device-key entries (`isAccountEntry`) never go there.
 */
export function machineGroups<R extends MachineRow>(
  devices: AccountDevice[],
  tree: R[],
  machineOf: (key: string) => string | undefined = () => undefined,
): { yours: AccountDevice[]; others: R[] } {
  const servers = new Set(devices.map((d) => d.server).filter((s): s is string => !!s));
  const machines = new Set(devices.map((d) => d.machine).filter(Boolean));
  const isYours = (r: R) => {
    if (servers.has(r.m.id)) return true;
    const mid = r.m.machineId || machineOf(r.m.id);
    return !!mid && machines.has(mid);
  };
  const mine = new Set(tree.filter(isYours).map((r) => r.m.id));
  const others = tree
    .filter((r) => !mine.has(r.m.id) && !isAccountEntry(r.m))
    .map((r) => {
      const parts = r.m.id.split("/");
      let lifted = 0;
      for (let i = 1; i < parts.length; i++) if (mine.has(parts.slice(0, i).join("/"))) lifted++;
      return lifted ? { ...r, depth: Math.max(1, r.depth - lifted) } : r;
    });
  return { yours: devices.filter((d) => !d.this), others };
}

/** How one of your devices stands, for its dot and hover: connected (its server entry is on), online, or last seen. */
export function deviceState(
  d: AccountDevice,
  connection?: { state: string; direct?: boolean },
): { dot: "on" | "online" | "connecting" | "off"; text: string } {
  if (connection?.state === "on") return { dot: "on", text: connection.direct ? "connected · direct" : "connected" };
  if (connection?.state === "connecting") return { dot: "connecting", text: "connecting…" };
  if (d.online) return { dot: "online", text: "online" };
  if (!d.seen) return { dot: "off", text: "not seen yet" };
  const when = new Date(d.seen * 1000).toLocaleString(undefined, { dateStyle: "medium", timeStyle: "short" });
  return { dot: "off", text: `last seen ${when}` };
}
