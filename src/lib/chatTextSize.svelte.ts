/**
 * Step 54: the chat's own text size (the − / + at the chat's top-right corner). It changes only the chat, and is kept
 * by this device (the window's local storage), never among a machine's settings, so each screen keeps its own size.
 */

const KEY = "jagnar.chatTextSize";

/** The sizes − / + step through, as a scale of the chat's normal size. */
export const SIZES = [0.8, 0.9, 1, 1.1, 1.2, 1.35, 1.5, 1.75] as const;
export const NORMAL = 1;

/** The size nearest to a kept value; anything unreadable is the normal size. */
export function readSize(raw: unknown): number {
  const n = typeof raw === "string" ? Number(raw) : raw;
  if (typeof n !== "number" || !Number.isFinite(n)) return NORMAL;
  return SIZES.reduce((best, s) => (Math.abs(s - n) < Math.abs(best - n) ? s : best), NORMAL as number);
}

/** One step smaller (dir -1) or bigger (dir +1), staying within the sizes. */
export function stepSize(current: number, dir: -1 | 1): number {
  const i = SIZES.indexOf(readSize(current) as (typeof SIZES)[number]);
  const j = Math.min(SIZES.length - 1, Math.max(0, i + dir));
  return SIZES[j];
}

function load(): number {
  try {
    return readSize(localStorage.getItem(KEY));
  } catch {
    return NORMAL;
  }
}

class ChatTextSize {
  value = $state(load());
  get smallest() {
    return this.value === SIZES[0];
  }
  get biggest() {
    return this.value === SIZES[SIZES.length - 1];
  }
  step(dir: -1 | 1) {
    this.value = stepSize(this.value, dir);
    try {
      localStorage.setItem(KEY, String(this.value));
    } catch {
      /* no storage: the size holds until the window closes */
    }
  }
}

export const chatTextSize = new ChatTextSize();
