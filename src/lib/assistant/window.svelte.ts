/**
 * The assistant's own window (PLAN-ASSISTANT 6): the face big, with widgets around it, on any monitor and full screen.
 * The main window answers the voice and runs plans, so it sends what the pop-out shows (the conversation and a glance
 * at the plan run) whenever that changes; the pop-out asks once when it opens. The window closes with the main window.
 */
import { emit, emitTo, listen, type UnlistenFn } from "@tauri-apps/api/event";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import type { PlanRun } from "$lib/plan/runner";
import type { TalkLine } from "$lib/stores/voice.svelte";
import { FLOAT_WINDOW } from "./float";

export const ASSISTANT_WINDOW = "assistant";
const SHARE = "assistant-share";
const WANT = "assistant-share-want";

/** A plan run in a few words for the widget: which plan, how far, what it does now. */
export interface RunGlance {
  running: boolean;
  file: string;
  status: PlanRun["status"];
  done: number;
  total: number;
  /** The step working now ("4. Title"), or "" between steps. */
  current: string;
  message: string;
}

export interface AssistantShare {
  lines: TalkLine[];
  run: RunGlance | null;
  /** Who talks for the voice now, shortly ("Cloudflare"): the big face's tag (owner 2026-12-21). */
  talker?: string;
}

export function runGlance(run: PlanRun | null, running: boolean): RunGlance | null {
  if (!run) return null;
  const now = run.steps.find((s) => s.status === "running");
  return {
    running,
    file: run.file.split(/[\\/]/).pop() ?? run.file,
    status: run.status,
    done: run.steps.filter((s) => s.status === "done").length,
    total: run.steps.length,
    current: now ? `${now.number ? `${now.number}. ` : ""}${now.title}` : "",
    message: run.message,
  };
}

/**
 * Main window: sends `get()` to the pop-out whenever it changes and when the pop-out asks. Runs for the window's
 * life; gives back the function that stops it.
 */
export function shareWithAssistantWindow(get: () => AssistantShare): () => void {
  const send = () => {
    const s = $state.snapshot(get());
    // the own window and the floating face (PLAN-ASSISTANT 7) both show it
    for (const to of [ASSISTANT_WINDOW, FLOAT_WINDOW]) void emitTo(to, SHARE, s).catch(() => {});
  };
  const stopEffect = $effect.root(() => {
    $effect(() => {
      void JSON.stringify(get()); // read everything, so any change sends again
      send();
    });
  });
  let unlisten: UnlistenFn | null = null;
  void listen(WANT, send).then((u) => (unlisten = u));
  return () => {
    stopEffect();
    unlisten?.();
  };
}

/** Pop-out: takes what the main window sends, and asks for it once now. Gives back the function that stops it. */
export async function followMainWindow(take: (s: AssistantShare) => void): Promise<() => void> {
  const un = await listen<AssistantShare>(SHARE, (e) => take(e.payload));
  // The main window gone: this window goes with it (it shows nothing without it).
  // (Its own destroyed event: "jagnar-window-project" also comes on every project switch.)
  const main = await WebviewWindow.getByLabel("main");
  const unGone = main
    ? await main.once(
        "tauri://destroyed",
        () => void import("@tauri-apps/api/window").then((w) => w.getCurrentWindow().close()),
      )
    : () => {};
  await emit(WANT);
  return () => {
    un();
    unGone();
  };
}

/** Opens the assistant's window, or brings it forward when it is open already. */
export async function openAssistantWindow(): Promise<void> {
  const open = await WebviewWindow.getByLabel(ASSISTANT_WINDOW);
  if (open) {
    await open.unminimize().catch(() => {});
    await open.setFocus();
    return;
  }
  const w = new WebviewWindow(ASSISTANT_WINDOW, {
    url: "assistant",
    title: "Jagnar assistant",
    width: 1100,
    height: 720,
    minWidth: 480,
    minHeight: 360,
    center: true,
    backgroundColor: "#030608",
    theme: "dark",
  });
  await new Promise<void>((resolve, reject) => {
    w.once("tauri://created", () => resolve());
    w.once("tauri://error", (e) => reject(new Error(String(e.payload))));
  });
}

/**
 * The monitor after the one the window is on (in the order the system lists them), or null with one monitor: the
 * window moves there, keeping its place on the screen as far as it fits.
 */
export function nextMonitorPlace(
  monitors: { x: number; y: number; w: number; h: number }[],
  win: { x: number; y: number; w: number; h: number },
): { x: number; y: number } | null {
  if (monitors.length < 2) return null;
  const cx = win.x + win.w / 2,
    cy = win.y + win.h / 2;
  let i = monitors.findIndex((m) => cx >= m.x && cx < m.x + m.w && cy >= m.y && cy < m.y + m.h);
  if (i < 0) i = 0;
  const from = monitors[i],
    to = monitors[(i + 1) % monitors.length];
  const fit = (off: number, size: number, room: number) => Math.max(0, Math.min(off, room - size));
  return { x: to.x + fit(win.x - from.x, win.w, to.w), y: to.y + fit(win.y - from.y, win.h, to.h) };
}

/** Moves a window (the assistant's own, from the main window) to the next monitor (6c: "Move to the other screen"). */
export async function moveToNextScreen(w: WebviewWindow): Promise<void> {
  const { availableMonitors, PhysicalPosition } = await import("@tauri-apps/api/window");
  const [pos, size, list] = await Promise.all([w.outerPosition(), w.outerSize(), availableMonitors()]);
  const to = nextMonitorPlace(
    list.map((m) => ({ x: m.position.x, y: m.position.y, w: m.size.width, h: m.size.height })),
    { x: pos.x, y: pos.y, w: size.width, h: size.height },
  );
  if (to) await w.setPosition(new PhysicalPosition(to.x, to.y));
}
