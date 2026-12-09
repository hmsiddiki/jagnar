/**
 * Step 57: the chat's microphone picks its listener. First the system's own recognition through the window's speech
 * API (on the Mac it runs on the Mac); else Jagnar's voice helper, which hears with the owner's Deepgram or Groq key
 * when one is set, else with its small local Whisper (fetched once, on first use). Works with Jagnar Voice off.
 */

export type Listener = "system" | "helper";

/** The part of the window's SpeechRecognition the microphone uses. */
export interface Recognition {
  lang: string;
  continuous: boolean;
  interimResults: boolean;
  onresult: ((e: { results: ArrayLike<ArrayLike<{ transcript: string }> & { isFinal?: boolean }> }) => void) | null;
  onerror: ((e: { error: string }) => void) | null;
  onend: (() => void) | null;
  onaudiostart?: (() => void) | null;
  start(): void;
  stop(): void;
  abort(): void;
}

type RecognitionClass = new () => Recognition;

/** The window's speech recognition, when it has one (WebKitGTK on Linux has none). */
export function systemRecognition(): RecognitionClass | null {
  const w = globalThis as unknown as {
    SpeechRecognition?: RecognitionClass;
    webkitSpeechRecognition?: RecognitionClass;
  };
  return w.SpeechRecognition ?? w.webkitSpeechRecognition ?? null;
}

/**
 * Errors that mean the system listener cannot work here (no permission, no service, no network for it, no
 * microphone, an unknown language): the helper takes over, and the system listener is not tried again until restart.
 */
const UNUSABLE = new Set(["not-allowed", "service-not-allowed", "network", "audio-capture", "language-not-supported"]);

let systemFailed = false;

/** Which listener the microphone uses now. */
export function pickListener(o: { os: string; hasSystem: boolean; systemFailed: boolean }): Listener {
  // Windows' webview has the API but sends the sound to a cloud service it has no key for.
  if (o.os === "windows") return "helper";
  return o.hasSystem && !o.systemFailed ? "system" : "helper";
}

export function listenerNow(os: string): Listener {
  return pickListener({ os, hasSystem: systemRecognition() !== null, systemFailed });
}

export interface DictationHandlers {
  /** The words heard (said once, at the end). */
  onText(text: string): void;
  /** The microphone is open and hearing. */
  onHearing?(): void;
  /** Listening ended (with or without words). */
  onDone(): void;
  /** The system listener cannot work here: the caller starts the helper instead. */
  onFallback(error: string): void;
}

export interface Dictation {
  stop(): void;
}

/** Starts the system's recognition for one message; null when the window has none. */
export function systemDictate(lang: string, h: DictationHandlers): Dictation | null {
  const Rec = systemRecognition();
  if (!Rec) return null;
  let rec: Recognition;
  try {
    rec = new Rec();
  } catch (e) {
    systemFailed = true;
    h.onFallback(String(e));
    return { stop() {} };
  }
  const words: string[] = [];
  let fellBack = false;
  let ended = false;
  rec.lang = lang;
  rec.continuous = false;
  rec.interimResults = false;
  rec.onaudiostart = () => h.onHearing?.();
  rec.onresult = (e) => {
    words.length = 0;
    for (let i = 0; i < e.results.length; i++) {
      const t = e.results[i][0]?.transcript?.trim();
      if (t) words.push(t);
    }
  };
  rec.onerror = (e) => {
    if (UNUSABLE.has(e.error)) {
      systemFailed = true;
      fellBack = true;
      h.onFallback(e.error);
    }
  };
  rec.onend = () => {
    if (ended) return;
    ended = true;
    if (fellBack) return;
    const text = words.join(" ").trim();
    if (text) h.onText(text);
    h.onDone();
  };
  try {
    rec.start();
  } catch (e) {
    systemFailed = true;
    h.onFallback(String(e));
    return { stop() {} };
  }
  return {
    stop() {
      try {
        rec.stop();
      } catch {
        /* already ended */
      }
    },
  };
}

/** Words added to a draft: after a space, or alone when the draft is empty. */
export function withWords(draft: string, text: string): string {
  const t = text.trim();
  if (!t) return draft;
  return draft.trim() ? `${draft.trimEnd()} ${t}` : t;
}

/** Tests only: forget a failed system listener. */
export function resetForTests(): void {
  systemFailed = false;
}
