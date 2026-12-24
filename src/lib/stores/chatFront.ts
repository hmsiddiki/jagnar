/**
 * Chats waiting while another app is in front: the window tells its desktop part when a chat of This PC starts or
 * stops waiting for the owner (a question card or a permission), and whether that chat used the screen tools.
 * The desktop part brings Jagnar forward or tells it, by Settings, Notifications ("When a chat waits for you"), and
 * puts the job's window back in front once answered. "forward" means Jagnar came forward: the chat is opened.
 */
import { invoke } from "@tauri-apps/api/core";

/** A line in which a chat uses (or asks to use) a screen tool. */
const SCREEN_TOOL = /"(?:name|tool_name)"\s*:\s*"mcp__jagnar__screen_(?:look|act|wait)"/;

const usedScreen = new Set<string>();
const waiting = new Set<string>();

/** A chat's open request: a permission or a question card the owner has not answered yet. */
export interface Ask {
  session: string;
  title: string;
  rid: string;
  tool: string;
  input: Record<string, unknown>;
}

/** What listeners hear: a chat started waiting on `ask`, or request `rid` of a chat was answered (anywhere). */
export type AskEvent = { kind: "ask"; ask: Ask } | { kind: "gone"; session: string; rid: string };

/** Open requests by chat, in the order they came (auto-allowed ones leave at once with their note). */
const openAsks = new Map<string, Map<string, { tool: string; input: Record<string, unknown> }>>();
const titles = new Map<string, string>();
const listeners = new Set<(e: AskEvent) => void>();

/** Hears chats' asks (the voice reads them aloud while it is on). Gives back the way to stop hearing. */
export function listenAsks(fn: (e: AskEvent) => void): () => void {
  listeners.add(fn);
  return () => listeners.delete(fn);
}

/** The oldest open request of chat `session`, if any. */
export function nextAsk(session: string): Ask | null {
  const first = openAsks.get(session)?.entries().next().value;
  if (!first) return null;
  const [rid, r] = first;
  return { session, title: titles.get(session) ?? "", rid, tool: r.tool, input: r.input };
}

/** Keeps a chat's requests from its lines: a permission request opens one, its answer (or an auto-allow) closes it. */
export function trackRequest(id: string, line: string): void {
  if (!line.includes('"control_request"') && !line.includes('"jagnar_permission"')) return;
  let msg: Record<string, unknown>;
  try {
    msg = JSON.parse(line) as Record<string, unknown>;
  } catch {
    return;
  }
  const req = (msg.request ?? {}) as Record<string, unknown>;
  const rid = String(msg.request_id ?? "");
  if (!rid) return;
  if (msg.type === "control_request" && req.subtype === "can_use_tool") {
    const m = openAsks.get(id) ?? new Map();
    m.set(rid, { tool: String(req.tool_name ?? ""), input: (req.input ?? {}) as Record<string, unknown> });
    openAsks.set(id, m);
  } else if (msg.type === "jagnar_permission" && openAsks.get(id)?.delete(rid)) {
    for (const fn of listeners) fn({ kind: "gone", session: id, rid });
  }
}

/** Whether `line` shows the chat using the screen. */
export function usesScreen(line: string): boolean {
  return SCREEN_TOOL.test(line);
}

/** A chat's line: remembered when it uses the screen. */
export function seeLine(id: string | null, line: string): void {
  if (!id) return;
  if (!usedScreen.has(id) && usesScreen(line)) usedScreen.add(id);
  trackRequest(id, line);
}

/** What a status change means here: the chat started waiting, was answered, or neither. */
export function change(was: boolean, status: string): "waiting" | "answered" | null {
  if (status === "waiting") return was ? null : "waiting";
  return was ? "answered" : null;
}

/** A chat's new status (This PC's chats only). `open` shows the chat when Jagnar came forward for it. */
export async function seeStatus(id: string, status: string, title: string, open: (id: string) => void): Promise<void> {
  if (title) titles.set(id, title);
  const what = change(waiting.has(id), status);
  if (!what) return;
  const now = what === "waiting";
  if (now) waiting.add(id);
  else waiting.delete(id);
  if (!now && status !== "waiting" && ["ended", "failed", "stopped"].includes(status)) openAsks.delete(id);
  const ask = now ? nextAsk(id) : null;
  if (ask) for (const fn of listeners) fn({ kind: "ask", ask });
  const did = await invoke<string>("chat_front", {
    session: id,
    waiting: now,
    screen: usedScreen.has(id),
    title,
  }).catch(() => "nothing");
  if (now && did === "forward") open(id);
}
