/**
 * O1 (f): when something the user started was refused for want of a sign-in (a chat message, a plan run, pairing a
 * machine), one question offers the sign-in: "Sign in" opens the browser sign-in for This PC. Background calls (a
 * saved machine connecting at start) only say it in their own place, never ask.
 */
import { errorText } from "$lib/api";
import { callThisPc } from "$lib/remote";
import { gateFeature, gateText, type GateFeature } from "$lib/gate";
import { account } from "./account.svelte";
import { confirmDialog } from "./confirm.svelte";

const TITLE: Record<GateFeature, string> = {
  agent: "Sign in to use the agent chat",
  plans: "Sign in to run plans",
  machines: "Sign in to use other machines",
  voice: "Sign in to use the voice assistant",
  tasks: "Sign in to use tasks and timers",
};

class GateStore {
  #asking = false;

  /**
   * Whether This PC is signed in, as its core keeps it (not the site: offline with a kept sign-in is signed in).
   * null until known, or when its master is too old to say.
   */
  signedIn = $state<boolean | null>(null);

  async refresh(): Promise<void> {
    try {
      this.signedIn = (await callThisPc<{ signedIn: boolean }>("gate_state")).signedIn;
    } catch {
      // Not known (an older master, or its link is being made): nothing is offered meanwhile.
    }
  }

  /**
   * When `e` is a sign-in refusal: asks once (not again while that question is open) and answers true, so the caller
   * shows no error of its own beside it. Signed in from here: the user tries again.
   */
  ask(e: unknown): boolean {
    const f = gateFeature(errorText(e));
    if (!f) return false;
    if (this.#asking) return true;
    this.#asking = true;
    void confirmDialog
      .ask(`${gateText(f)}\n\nSigning in opens jagnar.com in your browser.`, {
        title: TITLE[f],
        okLabel: "Sign in",
        cancelLabel: "Not now",
      })
      .then(async (yes) => {
        if (yes === true) await account.signIn(null);
        await this.refresh();
      })
      .finally(() => (this.#asking = false));
    return true;
  }
}

export const gate = new GateStore();
