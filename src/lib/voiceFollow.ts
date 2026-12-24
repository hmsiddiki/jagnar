/**
 * PLAN-VOICE-HANDS section J (owner 2026-12-22): the voice follows the chat it started.
 * - The first time the voice gives a chat something, it is sent straight away, and from then on that chat's answers
 *   are read aloud by themselves until the user says to stop reading.
 * - The next time the user wants something in that chat, the voice asks once whether it may act as the chat's voice.
 *   With the yes, what the user says is written into the chat box as a draft and sent only on a clear "send" (a
 *   mishearing must not cost a chat turn); it stays on until the user says stop. With a no, words go straight in as before.
 */

/** The chat (by its window) the voice follows, whether it reads that chat's answers, and whether it acts as its voice. */
export type Follow = {
  window: string;
  read: boolean;
  /** "no": not asked yet; "yes": acting as the chat's voice (drafts in the box); "declined": straight sends, never asked again. */
  voiceOf: "no" | "yes" | "declined";
};

/** The target of the yes/no asked before acting as the chat's voice. */
export const CHAT_VOICE_ASK = "chat-voice";

export const CHAT_VOICE_QUESTION =
  "Shall I be the chat's voice from now on? Then I write what you say into the chat box and send it only when you tell me to.";

/** The words of a text, lower case, any script (letters and digits only). */
function wordsOf(text: string): string[] {
  return text.toLowerCase().match(/[\p{L}\p{M}\p{N}]+/gu) ?? [];
}

/**
 * Whether a message for the chat comes from what the user said: most of its words were heard (Windows log 2026-12-23:
 * the voice sent its own list of ideas and a made-up status report as the user's words, and the chat's agent acted on
 * them). A light rewording passes; the voice's own wording, a translation or a message made from a half-heard fragment
 * does not, and is read back and sent only on a yes.
 */
export function fromHeard(message: string, heard: string): boolean {
  const said = new Set(wordsOf(heard));
  const words = wordsOf(message);
  if (!words.length) return false;
  const found = words.filter((w) => said.has(w)).length;
  return found / words.length >= 0.6;
}

/** The read-back asked before such a message goes to the chat. */
export function chatSendQuestion(message: string): string {
  return `I would send this to the chat: "${message}". Shall I send it?`;
}

/** A draft this long gets a suggestion to hear it before sending. */
const LONG_DRAFT = 280;

/** What a voice send to a chat leaves behind: that chat is followed (its answers read), its voice state kept. */
export function followAfterSend(f: Follow | null, window: string): Follow {
  return { window, read: true, voiceOf: f?.window === window ? f.voiceOf : "no" };
}

/** What happens with words for the chat in this window: sent straight, asked about first, or written as a draft. */
export function chatWordsGo(f: Follow | null, window: string): "send" | "ask" | "draft" {
  if (!f || f.window !== window) return "send";
  if (f.voiceOf === "yes") return "draft";
  return f.voiceOf === "no" ? "ask" : "send";
}

/** Stops reading the chat's answers; the follow ends when it is not the chat's voice either. */
export function readOff(f: Follow | null): Follow | null {
  if (!f) return null;
  return f.voiceOf === "yes" ? { ...f, read: false } : null;
}

/** Stops acting as the chat's voice (never asked again for this chat); the follow ends when it reads nothing either. */
export function voiceOff(f: Follow | null): Follow | null {
  if (!f) return null;
  return f.read ? { ...f, voiceOf: "declined" } : null;
}

/** What the face says while it only waits ("" when no chat is followed): the user sees that a chat is followed. */
export function followWords(f: Follow | null): string {
  if (!f) return "";
  if (f.voiceOf === "yes") return "I am the chat's voice";
  return f.read ? "Reading the chat's answers" : "";
}

/** Words added to what the chat box holds, with one space between. */
export function withDraft(box: string, words: string): string {
  const a = box.trimEnd();
  const b = words.trim();
  return a && b ? `${a} ${b}` : a || b;
}

/** What the voice says after writing into the box. */
export function draftSaid(box: string): string {
  if (!box.trim()) return "The chat box is empty now.";
  return box.length > LONG_DRAFT
    ? "It is in the chat box. It is long, so you may want to hear it first: say read it back, or say send."
    : "It is in the chat box. Say send when it is right, or tell me what to change.";
}

/** A table row as said aloud: its cells joined ("Photo: 5."); a separator row ("|---|") is dropped. */
function tableRow(line: string): string | null {
  const cells = line
    .trim()
    .replace(/^\|/, "")
    .replace(/\|$/, "")
    .split("|")
    .map((c) => c.trim());
  if (cells.every((c) => /^:?-{2,}:?$/.test(c) || !c)) return null;
  return `${cells.filter(Boolean).join(": ")}.`;
}

/**
 * A chat answer as it is read aloud: code left out, marks dropped, tables said row by row; a long one gives its start
 * and points to the chat (`max` Infinity reads it whole, as when the user asks for the full answer).
 */
export function spokenAnswer(text: string, max = 600): string {
  const plain = text
    .split("\n")
    .map((l) => (/^\s*\|.*\|\s*$/.test(l) ? tableRow(l) : l))
    .filter((l): l is string => l !== null)
    .join("\n")
    .replace(/```[\s\S]*?```/g, " (code in the chat) ")
    .replace(/`([^`]*)`/g, "$1")
    .replace(/\[([^\]]+)\]\([^)]+\)/g, "$1")
    .replace(/^\s{0,3}#{1,6}\s+/gm, "")
    .replace(/^\s*[-*+]\s+/gm, "")
    .replace(/(\*\*|__)(.*?)\1/g, "$2")
    .replace(/[ \t]+/g, " ")
    .trim();
  if (plain.length <= max) return plain;
  let out = "";
  for (const p of plain.split(/\n\s*\n/)) {
    const next = out ? `${out}\n\n${p}` : p;
    if (next.length > max) break;
    out = next;
  }
  if (!out) out = `${plain.slice(0, max).replace(/\s+\S*$/, "")}…`;
  return `${out}\n\nThe full answer is in the chat.`;
}

/** A long answer is read in short; asking for the rest reads it whole (Windows log 2026-12-22: "full answer" was sent). */
const FULL_ANSWER = ` A long answer is read in short and ends "The full answer is in the chat."; when the user then asks for the full answer or the rest, reply {"do":"read","back":1}, never send those words to the chat.`;

/** Told to the voice's models about the followed chat (nothing when none is followed). */
export function followLine(f: Follow | null, box: string): string {
  if (!f) return "";
  if (f.voiceOf !== "yes")
    return f.read
      ? `\nYou follow the chat in this window: its answers are read aloud by themselves when it finishes; {"do":"read_off"} when the user asks to stop that.${FULL_ANSWER}`
      : "";
  return `\nYou act as the chat's voice now (the user said yes). Words the user means for the chat are NOT sent: reply {"do":"draft","text":"..."} where text is the whole chat box after the change: what it holds plus their new words, or with the change they ask for (change, add, remove), in their words, never your own wording. {"do":"draft_read"} when they ask to hear what the box holds. {"do":"draft_send"} only when they clearly say to send it. {"do":"voice_off"} when they say to stop being the chat's voice. When they only say what the box holds or describe it (it is empty, it has X), they are not asking for a change: never draft, answer from what the box holds below.${f.read ? ` The chat's answers are read aloud by themselves; {"do":"read_off"} when they ask to stop that.${FULL_ANSWER}` : ""} Words meant for you yourself (a question to you, the time, "Hey Jagnar ...") are answered as usual. Decide by meaning, in any language.
The chat box holds now (not sent): ${box.trim() ? `"${box.trim()}"` : "nothing"}`;
}
