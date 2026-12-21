/**
 * PLAN-ASSISTANT 6c (owner 2026-12-20): the assistant is a layer in the main window over the right side (plan and
 * console). Its size follows what is going on and what the user does:
 * - Full: the whole right side (face, widgets, conversation) while the user is not working there;
 * - Docked: console size, bottom right, while a plan run or a voice job goes on, or after the user clicked into the
 *   plan (it sits over the console, which is not in use);
 * - Mini: a small corner card when the user works in the console, or in plan and console together;
 * - Hidden: switched off, hidden by hand, or while its own window is open.
 * It never covers the place being typed in. A size picked by hand wins for the rest of the session.
 */

export type LayerSize = "full" | "docked" | "mini" | "hidden";
export type WorkPlace = "plan" | "console";

/** How long a click or key in the plan or the console counts as "working there". */
export const RECENT_MS = 5 * 60_000;
/** Plan and console both used within this time of each other: working in both together. */
export const BOTH_MS = 90_000;

export interface LayerInput {
  /** The setting (Assistant: layer / off), or shown by hand this session. */
  enabled: boolean;
  /** The assistant's own window is open (the layer stays hidden then). */
  ownWindowOpen: boolean;
  /** A size picked by hand this session, or null. */
  handPick: LayerSize | null;
  /** The Mini was clicked to grow (until the user works in the plan or console again). */
  grown: boolean;
  /** A plan run or a voice job is going on. */
  busy: boolean;
  /** The console (terminal panel) is shown. */
  consoleShown: boolean;
  /** When the user last clicked or typed in the plan and in the console (ms; 0 = not yet). */
  used: Record<WorkPlace, number>;
  now: number;
}

const recent = (at: number, now: number) => at > 0 && now - at < RECENT_MS;

export function layerSize(i: LayerInput): LayerSize {
  if (!i.enabled || i.ownWindowOpen) return "hidden";
  if (i.handPick) return i.handPick;
  if (i.grown) return "full";
  const plan = recent(i.used.plan, i.now),
    cons = i.consoleShown && recent(i.used.console, i.now);
  if (cons && (!plan || i.used.console >= i.used.plan || Math.abs(i.used.plan - i.used.console) < BOTH_MS))
    return "mini";
  // Docked sits over the console: with no console shown it would cover the plan being worked in.
  if (plan) return i.consoleShown ? "docked" : "mini";
  if (i.busy) return i.consoleShown ? "docked" : "mini";
  return "full";
}

/**
 * Where the Mini sits: "low" is the bottom right corner (over the console's corner), "high" the plan's bottom right
 * corner just above the console (with no console: the bottom right corner). Always away from the place used last.
 */
export function miniSpot(i: Pick<LayerInput, "consoleShown" | "used">): "low" | "high" {
  if (!i.consoleShown) return "high";
  return i.used.console > i.used.plan ? "high" : "low";
}

/**
 * Whether a big face shows somewhere: in the window (the layer full or docked; Mini shows only a small orb), in its own
 * window, or flying over the screen. The sidebar's face is plain meanwhile (owner 2026-12-21), so two moving faces never
 * cost twice.
 */
export function bigFaceShown(size: LayerSize, ownOpen: boolean, floatOpen: boolean): boolean {
  return ownOpen || floatOpen || size === "full" || size === "docked";
}

/** Owner 2026-12-22: how much of the window must be out of sight, and for how long, before the face floats. */
export const AUTO_FLOAT_COVERED = 0.6;
export const AUTO_FLOAT_AFTER_MS = 1500;

/**
 * Whether the big face may become the floating head while other apps hide the window: only when the big face shows
 * in the window (not small, not hidden by the user, not already in its own window or floating) and the setting
 * allows it ("busy": only while it talks, listens or works, or a plan runs).
 */
export function mayAutoFloat(i: {
  setting: "busy" | "always" | "off";
  size: LayerSize;
  ownOpen: boolean;
  floatOpen: boolean;
  busy: boolean;
}): boolean {
  if (i.setting === "off" || i.ownOpen || i.floatOpen) return false;
  if (i.size !== "full" && i.size !== "docked") return false;
  return i.setting === "always" || i.busy;
}

/** How long after the window gets the focus a click still counts as the one that brought it forward. */
export const FRONT_CLICK_MS = 600;

/**
 * True when a click only brings the window forward from the back (so the big face must not shrink for it). WebView2
 * may send that click's pointerdown before the window's focus event while document.hasFocus() already says yes, so
 * a click before the focus event that follows a blur, or within FRONT_CLICK_MS after it, counts as well.
 */
export function frontClick(now: number, blurredAt: number, focusedAt: number, focused: boolean): boolean {
  if (!focused) return true;
  if (blurredAt === 0) return false;
  return focusedAt < blurredAt || now - focusedAt < FRONT_CLICK_MS;
}
