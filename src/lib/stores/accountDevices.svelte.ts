/**
 * PLAN-ACCOUNT-DEVICES 5: your devices, as This PC's master keeps them (account_list.rs). Read when the window starts
 * following This PC's servers, and changed by `{"accountDevices": [...]}` on that same `remote_watch` stream.
 */
import { callThisPc } from "$lib/remote";
import type { AccountDevice } from "$lib/accountDevices";

class AccountDevicesStore {
  /** This PC first, then your other devices by name; empty when This PC is not signed in. */
  list = $state<AccountDevice[]>([]);

  async load(): Promise<void> {
    try {
      this.set(await callThisPc<AccountDevice[]>("account_list"));
    } catch {
      // An older master without the list: no devices show.
    }
  }

  set(list: AccountDevice[] | null | undefined): void {
    this.list = Array.isArray(list) ? list : [];
  }

  /**
   * Opens one of your devices: answers the id of the server entry that reaches it, an existing pairing with it or
   * else an entry that links by the two devices' own keys through the relay (kept by This PC's master just now).
   */
  async open(id: string): Promise<string> {
    const got = await callThisPc<{ server: string }>("account_device_open", { id });
    return got.server;
  }
}

export const accountDevices = new AccountDevicesStore();
