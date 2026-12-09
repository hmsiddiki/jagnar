/**
 * Step 56: the chat's speaker (beside − / +) reads the last answer with the browser's own speech (speechSynthesis),
 * so it works with Jagnar Voice off and no sound service running. Pressed again, it stops. Where the window has no
 * speech (WebKitGTK on Linux), This PC's core reads with the system's speech (speech-dispatcher).
 */
import { speakable } from "$lib/agent/speakable";
import { platform } from "$lib/platform.svelte";
import { callThisPc } from "$lib/remote";

/** Text in parts a speech engine reads whole: by paragraph, long ones by sentence (some engines stop long ones). */
export function speechParts(text: string, max = 220): string[] {
  const out: string[] = [];
  for (const para of text.split(/\n\s*\n/)) {
    const p = para.replace(/\s+/g, " ").trim();
    if (!p) continue;
    if (p.length <= max) {
      out.push(p);
      continue;
    }
    let cur = "";
    for (const s of p.match(/[^.!?]+[.!?]*\s*/g) ?? [p]) {
      if (cur && (cur + s).length > max) {
        out.push(cur.trim());
        cur = "";
      }
      cur += s;
    }
    if (cur.trim()) out.push(cur.trim());
  }
  return out;
}

function engine(): SpeechSynthesis | null {
  return typeof speechSynthesis === "undefined" ? null : speechSynthesis;
}

class ReadAloud {
  speaking = $state(false);
  #run = 0;

  /** Why the last reading could not be heard (the system has no speech), shown on the button. */
  error = $state("");

  /** The window's own speech (WebKitGTK on Linux has none). */
  get #inWindow(): boolean {
    return engine() !== null && typeof SpeechSynthesisUtterance !== "undefined";
  }

  /** Read by This PC's core with the system's speech (Linux windows without speech). */
  get #byCore(): boolean {
    return !this.#inWindow && platform.os === "linux";
  }

  get available(): boolean {
    return this.#inWindow || this.#byCore;
  }

  /** Reads `markdown` aloud, or stops when it is reading. */
  toggle(markdown: string): void {
    if (this.speaking) return this.stop();
    const parts = speechParts(speakable(markdown));
    if (!parts.length) return;
    if (this.#byCore) {
      const run = ++this.#run;
      this.speaking = true;
      this.error = "";
      callThisPc("voice_read", { parts })
        .catch((e) => {
          if (run === this.#run) this.error = String(e);
        })
        .finally(() => this.#ended(run));
      return;
    }
    const s = engine();
    if (!s) return;
    const run = ++this.#run;
    s.cancel();
    this.speaking = true;
    parts.forEach((p, i) => {
      const u = new SpeechSynthesisUtterance(p);
      if (i === parts.length - 1) u.onend = () => this.#ended(run);
      u.onerror = () => this.#ended(run);
      s.speak(u);
    });
  }

  stop(): void {
    this.#run++;
    this.speaking = false;
    if (this.#byCore) void callThisPc("voice_read_stop").catch(() => {});
    else engine()?.cancel();
  }

  #ended(run: number) {
    if (run === this.#run) this.speaking = false;
  }
}

export const readAloud = new ReadAloud();
