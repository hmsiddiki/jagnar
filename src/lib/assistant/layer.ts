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
  /** A file, picture or page is shown in the work area (not the plan): the face steps aside to Mini (owner 2026-12-22). */
  viewing: boolean;
  /** When the user last clicked or typed in the plan and in the console (ms; 0 = not yet). */
  used: Record<WorkPlace, number>;
  now: number;
}

const recent = (at: number, now: number) => at > 0 && now - at < RECENT_MS;

export function layerSize(i: LayerInput): LayerSize {
  if (!i.enabled || i.ownWindowOpen) return "hidden";
  if (i.handPick) return i.handPick;
  if (i.grown) return "full";
  if (i.viewing) return "mini";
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

/**
 * Owner 2026-12-22: what the work area shows, as one key (null: nothing, an empty editor). Every opener goes through
 * the work area's view and the editor's tabs (a click, the chat, the voice, a card or chip on the stage), so this one
 * key covers them all: a file or picture is "editor:<tab>", any other view its own name ("plan", "preview",
 * "organiser", "diff" ...). A new view (Notes, later) needs nothing here: it is content by being a view.
 */
export function contentKey(view: string, activeKey: string | null, editorHasTabs: boolean): string | null {
  if (view === "editor") return editorHasTabs && activeKey ? `editor:${activeKey}` : null;
  return view;
}

/**
 * What a change of the work area's content means for the face: "opened" (something was opened, the big face steps
 * aside to Mini), "closed" (nothing to look at any more, it comes back), "start" (the first look, or what the app
 * puts back while `settling`, see CONTENT_SETTLE_MS: not opened by anyone), or "same".
 */
export function contentChange(
  prev: string | null | undefined,
  next: string | null,
  settling = false,
): "same" | "closed" | "start" | "opened" {
  if (prev === next) return "same";
  if (next === null) return "closed";
  return prev === undefined || settling ? "start" : "opened";
}

/** How long after the work pane's first look the app is still putting back its saved tabs and view. */
export const CONTENT_SETTLE_MS = 3000;

/**
 * The hand pick after something was opened: a big size picked earlier (Full, Docked, also by the voice's "bigger")
 * gives way, the newer act wins (owner 2026-12-22: a picture opened stayed behind a Full picked before); Mini and
 * Hide stay, and so does full screen.
 */
export function pickAfterOpen(handPick: LayerSize | null, screenFull: boolean): LayerSize | null {
  if (screenFull) return handPick;
  return handPick === "full" || handPick === "docked" ? null : handPick;
}

/**
 * Owner 2026-12-22: the work column (the third column) was turned off or on. Off: a face that would show in the
 * window floats out instead of disappearing with the column (not when hidden by hand or switched off, in its own
 * window, or already floating). On: a face that floated for that reason comes back into the window.
 */
export function columnFloatStep(i: {
  workShown: boolean;
  wasShown: boolean;
  size: LayerSize;
  ownOpen: boolean;
  floatOpen: boolean;
  /** The face floated out because the column was turned off. */
  columnFloated: boolean;
}): "float" | "back" | null {
  if (i.workShown === i.wasShown) return null;
  if (!i.workShown) return !i.ownOpen && !i.floatOpen && i.size !== "hidden" ? "float" : null;
  return i.columnFloated && i.floatOpen ? "back" : null;
}

/**
 * How the stage lays out at its measured size (owner 2026-12-22: in small spaces the cards covered the face and the
 * talk). "wide": cards on the left, face in the middle, talk on the right (big spaces, as before); "side": a row of
 * small chips on top, the face with the talk beside it (wide but low, as when docked); "stack": chips, face, then the
 * talk below it (narrow). The face fills about 0.7 of its box's height; the side columns take 304 px each side
 * (246 px when compact), so "wide" needs both to fit beside the face, and room in height for the three cards.
 */
export type StageFit = "wide" | "side" | "stack";

export function stageFit(width: number, height: number, compact: boolean): StageFit {
  if (width <= 0 || height <= 0) return "wide"; // not measured yet
  const faceBox = compact ? height - 8 : 0.86 * (height - 32);
  const side = compact ? 246 : 304;
  const tallEnough = compact || height >= 440;
  if (tallEnough && width >= 0.7 * faceBox + 2 * side) return "wide";
  return width >= height * 1.3 ? "side" : "stack";
}

/**
 * The most height the talk may take (px). Stacked (owner 2026-12-22: half the page was the log), it is a small log
 * strip at the bottom: a fifth of the height, never under about three short lines; beside the face it may use it all.
 */
export function talkRoom(fit: StageFit, height: number): number {
  return fit === "stack" ? Math.max(72, Math.round(height * 0.2)) : height;
}

/** Whether the chips row has room (always outside docked; docked only when it is not too small). */
export function stageChips(fit: StageFit, width: number, height: number, compact: boolean): boolean {
  if (fit === "wide") return false;
  return !compact || (width >= 360 && height >= 190);
}
