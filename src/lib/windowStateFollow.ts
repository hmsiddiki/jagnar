/**
 * Step 78: answers the master's question for this window's state as text (a look at Jagnar's own window asks for it).
 * The master sends `{ask: id}` on a stream; the answer goes back as `window_state_answer`.
 */
import { Channel } from "@tauri-apps/api/core";
import { projects } from "$lib/stores/projects.svelte";
import { ui } from "$lib/stores/ui.svelte";
import { callThisPc, machineName, onThisPcLinkEnd, shownMachine } from "$lib/remote";
import { windowState, type PageElement } from "$lib/windowState";

/** The state of this window now. */
export function currentWindowState(): string {
  const machine = shownMachine();
  return windowState(document.body as unknown as PageElement, {
    project: projects.current?.name,
    machine: machine ? machineName(machine) : undefined,
    view: ui.view,
    settings: ui.settings,
  });
}

async function follow(): Promise<void> {
  const events = new Channel<{ ask?: number }>();
  events.onmessage = (e) => {
    if (typeof e?.ask !== "number") return;
    let text: string;
    try {
      text = currentWindowState();
    } catch (err) {
      text = `The window could not read its own state (${String(err)}).`;
    }
    void callThisPc("window_state_answer", { id: e.ask, text }).catch(() => {});
  };
  await callThisPc("window_state_watch", { onEvent: events });
}

/** Starts answering; followed again after This PC's master restarted. */
export async function startWindowState(): Promise<void> {
  await onThisPcLinkEnd(() => void follow().catch(() => {}));
  await follow().catch(() => {});
}
