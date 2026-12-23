/**
 * The central Jagnar account at jagnar.com (Milestone 19), per machine (migration M2): each machine keeps its own
 * sign-in, and the window shows the shown machine's. A browser sign-in begins on that machine, which makes the sign-in
 * address; this window opens it in this computer's browser, catches the site's answer and hands the one-time code back
 * to the machine, which alone trades it for tokens. A server can also be signed in with an application password
 * (`jagnar-master login`). Signing in is optional: everything else works without it.
 */
import { invoke } from "@tauri-apps/api/core";
import { errorText } from "$lib/api";
import { callOn } from "$lib/remote";
import { switcher } from "./switcher.svelte";

export interface Account {
  site: string;
  user_id: string;
  name: string;
  email: string;
  /** "browser" (the site's sign-in page) or "password" (an application password, `jagnar-master login`). */
  via: string;
}

/** O1-D: one device signed in to the account, as the site lists it. */
export interface Device {
  id: string;
  name: string;
  system: string;
  /** "desktop" or "server". */
  kind: string;
  version: string;
  signed_in: number;
  seen: number;
  /** "browser" or "password" (an application password). */
  via: string;
  /** O1-M: when it last wrote its synced memory (0 or missing: never). */
  memory?: number;
  /** The machine that asked. */
  this: boolean;
}

/** PLAN-ACCOUNT-DEVICES 12: two-step sign-in (an authenticator app code) of the account, as jagnar.com tells it. */
export interface TwoStep {
  on: boolean;
  /** Unused backup codes (0 while off). */
  backupLeft: number;
  /** The site's page to turn it on or off. */
  manage: string;
}

interface Begun {
  url: string;
  state: string;
}

/** This PC is "". */
const key = (machine: string | null) => machine ?? "";

/** Answers that mean "no sign-in kept here", never an error to show. */
const signedOut = (why: string) => why === "Not signed in." || why.startsWith("Signed out");

/** O1 (f): This PC signed in or out: the app's gate looks again at its next call to another machine. */
function gateForget(): void {
  invoke("gate_forget").catch(() => {});
}

class AccountStore {
  #accounts = $state<Record<string, Account | null>>({});
  #errors = $state<Record<string, string>>({});
  /** The machine whose browser sign-in is waiting ("" This PC); null when none is (one at a time: one port). */
  waitingFor = $state<string | null>(null);

  /** The shown machine's account. */
  get account(): Account | null {
    return this.#accounts[key(switcher.shown)] ?? null;
  }

  get error(): string {
    return this.#errors[key(switcher.shown)] ?? "";
  }

  get waiting(): boolean {
    return this.waitingFor !== null;
  }

  accountOn(machine: string | null): Account | null {
    return this.#accounts[key(machine)] ?? null;
  }

  #set(machine: string | null, account: Account | null, error = ""): void {
    const k = key(machine);
    this.#accounts = { ...this.#accounts, [k]: account };
    this.#errors = { ...this.#errors, [k]: error };
  }

  /** Who is signed in on a machine, from its kept sign-in (quietly; no sign-in page). */
  async load(machine: string | null = switcher.shown): Promise<void> {
    try {
      this.#set(machine, await callOn<Account>(machine, "account_me", {}));
    } catch (e) {
      const why = errorText(e);
      // Offline is not signed out: the machine keeps its sign-in for next time.
      this.#set(machine, null, signedOut(why) ? "" : why);
    }
  }

  /** Signs a machine in through this computer's browser. */
  async signIn(machine: string | null = switcher.shown): Promise<void> {
    if (this.waiting) return;
    this.waitingFor = key(machine);
    this.#errors = { ...this.#errors, [key(machine)]: "" };
    try {
      const b = await callOn<Begun>(machine, "account_begin", {});
      const code = await invoke<string>("account_wait", { url: b.url, state: b.state });
      this.#set(machine, await callOn<Account>(machine, "account_finish", { state: b.state, code }));
      if (!machine) gateForget();
    } catch (e) {
      const why = errorText(e);
      if (why !== "Sign-in cancelled.") this.#errors = { ...this.#errors, [key(machine)]: why };
    } finally {
      this.waitingFor = null;
    }
  }

  cancel(): void {
    invoke("account_cancel").catch(() => {});
  }

  async signOut(machine: string | null = switcher.shown): Promise<void> {
    try {
      await callOn(machine, "account_sign_out", {});
      if (!machine) gateForget();
      this.#set(machine, null);
      this.#devices = { ...this.#devices, [key(machine)]: [] };
      this.#twoStep = { ...this.#twoStep, [key(machine)]: null };
    } catch (e) {
      this.#errors = { ...this.#errors, [key(machine)]: errorText(e) };
    }
  }

  // ---------------------------------------------------------------- O1-D: your devices

  #devices = $state<Record<string, Device[]>>({});
  #deviceErrors = $state<Record<string, string>>({});

  /** The account's devices, as the shown machine's sign-in sees them (this machine first). */
  get devices(): Device[] {
    return this.#devices[key(switcher.shown)] ?? [];
  }

  get devicesError(): string {
    return this.#deviceErrors[key(switcher.shown)] ?? "";
  }

  /** One devices call: the new list, or why not. Signed out by the site: the account goes too, and says why. */
  async #devicesCall(machine: string | null, cmd: string, args: Record<string, unknown>): Promise<boolean> {
    const k = key(machine);
    try {
      const list = await callOn<Device[]>(machine, cmd, args);
      this.#devices = { ...this.#devices, [k]: Array.isArray(list) ? list : [] };
      this.#deviceErrors = { ...this.#deviceErrors, [k]: "" };
      return true;
    } catch (e) {
      const why = errorText(e);
      if (signedOut(why)) {
        this.#set(machine, null, why.startsWith("Signed out by the site") ? why : "");
        this.#devices = { ...this.#devices, [k]: [] };
      } else {
        this.#deviceErrors = { ...this.#deviceErrors, [k]: why };
      }
      return false;
    }
  }

  async loadDevices(machine: string | null = switcher.shown): Promise<void> {
    await this.#devicesCall(machine, "account_devices", {});
  }

  /** Renames a device of the account; answers "" or why not. */
  async renameDevice(id: string, name: string, machine: string | null = switcher.shown): Promise<string> {
    if (!name.trim()) return "Give the device a name.";
    const ok = await this.#devicesCall(machine, "account_device_rename", { id, name: name.trim() });
    return ok ? "" : this.#deviceErrors[key(machine)] || "Not renamed.";
  }

  /** Signs another device out (this one signs out with signOut). */
  async signOutDevice(id: string, machine: string | null = switcher.shown): Promise<void> {
    await this.#devicesCall(machine, "account_device_sign_out", { id });
  }

  // ---------------------------------------------------------------- PLAN-ACCOUNT-DEVICES 12: two-step sign-in

  #twoStep = $state<Record<string, TwoStep | null>>({});

  /** Two-step sign-in of the shown machine's account; null while not known (an older site, offline, signed out). */
  get twoStep(): TwoStep | null {
    return this.#twoStep[key(switcher.shown)] ?? null;
  }

  /** Asks the machine's sign-in whether two-step is on. Quiet when it cannot tell; signed out by the site: as above. */
  async loadTwoStep(machine: string | null = switcher.shown): Promise<void> {
    const k = key(machine);
    try {
      const t = await callOn<TwoStep>(machine, "account_two_step", {});
      this.#twoStep = { ...this.#twoStep, [k]: t && typeof t.on === "boolean" ? t : null };
    } catch (e) {
      const why = errorText(e);
      this.#twoStep = { ...this.#twoStep, [k]: null };
      if (why.startsWith("Signed out by the site")) this.#set(machine, null, why);
    }
  }
}

export const account = new AccountStore();
