/**
 * Errors the window did not catch are written to This PC's master log (master.log), so a window that stops
 * following clicks leaves its cause behind (bank r71, F51: a release window has no console to read). At most a few
 * a minute, each cut short; nothing is shown to the owner.
 */
import { callThisPc } from "./remote";

let sent: number[] = [];

export function errorLine(kind: string, e: unknown): string {
  const err = e instanceof Error ? e : null;
  const text = err ? `${err.name}: ${err.message}\n${err.stack ?? ""}` : String(e);
  return `${kind}: ${text}`.slice(0, 2000);
}

function send(line: string) {
  const now = Date.now();
  sent = sent.filter((t) => now - t < 60_000);
  if (sent.length >= 5) return;
  sent.push(now);
  callThisPc("window_error", { text: line }).catch(() => {});
}

/** An error a part of the window caught itself (a boundary), kept the same way. */
export function reportWindowError(kind: string, e: unknown) {
  send(errorLine(kind, e));
}

export function recordWindowErrors(target: Window = window) {
  target.addEventListener("error", (ev) => send(errorLine("error", ev.error ?? ev.message)));
  target.addEventListener("unhandledrejection", (ev) => send(errorLine("unhandled promise", ev.reason)));
}
