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

/** Whether `line` shows the chat using the screen. */
export function usesScreen(line: string): boolean {
  return SCREEN_TOOL.test(line);
}

/** A chat's line: remembered when it uses the screen. */
export function seeLine(id: string | null, line: string): void {
  if (id && !usedScreen.has(id) && usesScreen(line)) usedScreen.add(id);
}

/** What a status change means here: the chat started waiting, was answered, or neither. */
export function change(was: boolean, status: string): "waiting" | "answered" | null {
  if (status === "waiting") return was ? null : "waiting";
  return was ? "answered" : null;
}

/** A chat's new status (This PC's chats only). `open` shows the chat when Jagnar came forward for it. */
export async function seeStatus(id: string, status: string, title: string, open: (id: string) => void): Promise<void> {
  const what = change(waiting.has(id), status);
  if (!what) return;
  const now = what === "waiting";
  if (now) waiting.add(id);
  else waiting.delete(id);
  const did = await invoke<string>("chat_front", { session: id, waiting: now, screen: usedScreen.has(id), title }).catch(
    () => "nothing",
  );
  if (now && did === "forward") open(id);
}
