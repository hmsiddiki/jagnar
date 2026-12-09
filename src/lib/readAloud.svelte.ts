/**
 * Step 56: the chat's speaker (beside − / +) reads the last answer with the browser's own speech (speechSynthesis),
 * so it works with Jagnar Voice off and no sound service running. Pressed again, it stops.
 */
import { speakable } from "$lib/agent/speakable";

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

  /** This window can speak (WebKitGTK on Linux may have no speech). */
  get available(): boolean {
    return engine() !== null && typeof SpeechSynthesisUtterance !== "undefined";
  }

  /** Reads `markdown` aloud, or stops when it is reading. */
  toggle(markdown: string): void {
    if (this.speaking) return this.stop();
    const s = engine();
    const parts = speechParts(speakable(markdown));
    if (!s || !parts.length) return;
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
    engine()?.cancel();
  }

  #ended(run: number) {
    if (run === this.#run) this.speaking = false;
  }
}

export const readAloud = new ReadAloud();
