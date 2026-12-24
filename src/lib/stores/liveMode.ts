// Live mode in the window (docs/PLAN-LIVE-MODE.md step 6): the state the window shows, built from the voice's
// "live*" events. Gemini's transcripts come in pieces; they are joined into one line per speaker and turn.

export type LiveState = "off" | "connecting" | "watching";

export interface Live {
  state: LiveState;
  paused: boolean;
  /** The user's words of this turn so far, and Jagnar's. */
  you: string;
  jagnar: string;
  /** Why it ended, when it ended by itself ("" when stopped). */
  why: string;
  /** The screen worker's question waiting for the user's answer. */
  asks: string;
}

export const LIVE_OFF: Live = { state: "off", paused: false, you: "", jagnar: "", why: "", asks: "" };

/** Where the user's yes to the one-time notice is kept. */
export const LIVE_NOTICE_KEY = "jagnar.liveNoticeSeen";

/** The one-time notice before the first start. */
export const LIVE_NOTICE =
  "Live mode sends what you say and what is on your screen to Google Gemini while it is on. With a free Google key, Google may use it to improve its products and people at Google may read some of it. It sends nothing while it is off; stop it with the Live button or say stop watching.";

export type LiveLine = { who: "you" | "jagnar"; text: string };

/** Joins a transcript piece to the text so far (pieces carry their own spaces most of the time). */
function join(sofar: string, piece: string): string {
  if (!sofar) return piece.trimStart();
  if (/\s$/.test(sofar) || /^[\s,.!?;:]/.test(piece)) return sofar + piece;
  return `${sofar} ${piece}`;
}

/** One live event: the new state and the finished lines to add to the conversation. */
export function liveEvent(l: Live, e: Record<string, unknown>): { live: Live; lines: LiveLine[] } {
  const lines: LiveLine[] = [];
  const flush = (who: "you" | "jagnar", n: Live): Live => {
    const text = n[who].trim();
    if (text) lines.push({ who, text });
    return { ...n, [who]: "" };
  };
  let n = { ...l };
  switch (e.ev) {
    case "live": {
      const st = String(e.state ?? "off");
      if (st === "off") {
        n = flush("jagnar", flush("you", n));
        n = { ...LIVE_OFF, why: e.why && e.why !== "stopped" ? String(e.why) : "" };
      } else if (st === "connecting" || st === "watching") {
        n.state = st;
        n.why = "";
      }
      break;
    }
    case "live_heard":
      n = flush("jagnar", n);
      n.you = join(n.you, String(e.text ?? ""));
      if (n.asks) n.asks = "";
      break;
    case "live_said":
      n = flush("you", n);
      n.jagnar = join(n.jagnar, String(e.text ?? ""));
      break;
    case "live_turn":
      n = flush("jagnar", flush("you", n));
      break;
    case "live_job_asks":
      n.asks = String(e.text ?? "");
      break;
    default:
      return { live: l, lines };
  }
  return { live: n, lines };
}

/**
 * The conversation as shown while live: the finished lines and the words of this turn so far (the user's or
 * Jagnar's, as they come), so a long answer shows while it is said, not only when its turn ends.
 */
export function liveLines<T extends { who: "you" | "jagnar"; text: string; at: number }>(
  lines: T[],
  l: Live,
  at = Date.now(),
): T[] {
  if (l.state === "off") return lines;
  const now = (["you", "jagnar"] as const)
    .filter((who) => l[who].trim())
    .map((who) => ({ who, text: l[who].trim(), at }) as T);
  return now.length ? [...lines, ...now] : lines;
}

/** The status line under the face while live. */
export function liveStatus(l: Live): string {
  if (l.state === "connecting") return "Live: connecting to Gemini…";
  if (l.state !== "watching") return l.why ? `Live mode ended: ${l.why}` : "";
  if (l.asks) return `Live: waiting for your answer: ${l.asks}`;
  return l.paused ? "Live: listening (screen paused)" : "Live: watching your screen";
}
