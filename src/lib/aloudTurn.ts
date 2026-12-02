/** Which talk reads its first line aloud (owner 2026-12-03: "not the first one, the shown one"): a talk asks when it
 * comes into view; of the talks that come into view together (the Inbox opening, a panel with several questions),
 * only the topmost on screen reads. One that scrolls into view later reads then. */

interface Ask {
  top: number;
  read: () => void;
}

let waiting: Ask[] = [];
let timer: ReturnType<typeof setTimeout> | null = null;

/** The topmost of the talks that came into view together. */
export function pickTopmost<T extends { top: number }>(asks: T[]): T | null {
  return asks.reduce<T | null>((best, a) => (!best || a.top < best.top ? a : best), null);
}

/** A talk in view asks to read; `top` is its place on screen. Settled a moment later, all at once. */
export function askToRead(top: number, read: () => void, settleMs = 250): void {
  waiting.push({ top, read });
  if (timer) return;
  timer = setTimeout(() => {
    const pick = pickTopmost(waiting);
    waiting = [];
    timer = null;
    pick?.read();
  }, settleMs);
}
