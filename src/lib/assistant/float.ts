/**
 * PLAN-ASSISTANT 7: the face floating on top of everything. Only the face takes clicks: the window is told to let the
 * mouse through everywhere else, and the float asks often where the mouse is to switch that on and off. These are the
 * rules for it, and for what the voice (or a button) asks of the assistant's view.
 */

/** The floating window's label (route assistant-float). */
export const FLOAT_WINDOW = "assistant-float";
/** Where the user left it (logical pixels, shared by the main window and the float). */
export const FLOAT_POS_KEY = "jagnar.assistantFloat.pos";

/**
 * Whether a point of the floating window takes clicks: inside the head (an oval round the face) or, while the small
 * buttons show, on their strip at the bottom. `fx`/`fy` are 0..1 across the window.
 */
export function onFace(fx: number, fy: number, buttonsShown: boolean): boolean {
  if (fx < 0 || fx > 1 || fy < 0 || fy > 1) return false;
  const dx = (fx - 0.5) / 0.34,
    dy = (fy - 0.47) / 0.42;
  if (dx * dx + dy * dy <= 1) return true;
  return buttonsShown && fy >= 0.8 && fx >= 0.25 && fx <= 0.75;
}

/** The mouse (screen, physical pixels) as 0..1 across a window at `pos` with `size` (physical pixels). */
export function windowFraction(
  mouse: { x: number; y: number },
  pos: { x: number; y: number },
  size: { width: number; height: number },
): { fx: number; fy: number } {
  return { fx: (mouse.x - pos.x) / Math.max(1, size.width), fy: (mouse.y - pos.y) / Math.max(1, size.height) };
}

/**
 * What can be asked of the assistant's view: show it (in the window), hide it, float it on top of everything, or
 * bring the floating face back into the window.
 */
export type ViewAsk = "show" | "hide" | "float" | "back" | "fullscreen" | "window" | "compact" | "big";

/** The voice helper's "assistant_view" event ({view} or the older {show}) as one ask. */
const VIEW_ASKS = ["show", "hide", "float", "back", "fullscreen", "window", "compact", "big"] as const;

export function viewAskOf(e: { view?: unknown; show?: unknown }): ViewAsk {
  if (typeof e.view === "string" && (VIEW_ASKS as readonly string[]).includes(e.view)) return e.view as ViewAsk;
  return e.show === false ? "hide" : "show";
}

/** A saved place, or null when there is none or it is broken. */
export function readFloatPos(raw: string | null): { x: number; y: number } | null {
  if (!raw) return null;
  try {
    const p = JSON.parse(raw) as { x?: unknown; y?: unknown };
    return typeof p.x === "number" && typeof p.y === "number" && isFinite(p.x) && isFinite(p.y)
      ? { x: p.x, y: p.y }
      : null;
  } catch {
    return null;
  }
}
