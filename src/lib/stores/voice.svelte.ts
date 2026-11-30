/**
 * O4 V-A: This PC's voice as the window sees it. The voice itself runs in This PC's master (the qanuvi-voice helper);
 * the window follows what it says (wake, listening, heard, speaking, idle, the setup's progress), sends it commands
 * (listen, speak, stop, mute) and keeps its settings (Settings, Voice). Every window follows the same voice.
 */
import { Channel, invoke } from "@tauri-apps/api/core";
import { callThisPc, onThisPcLinkEnd } from "$lib/remote";
import { plainGate } from "$lib/gate";
import { freeDecide } from "./brain.svelte";

export type VoiceSettings = {
  on: boolean;
  wake: boolean;
  /** How it shows that it listens: a silent desktop notice (with the tray), or a small always-on-top bubble. */
  sign: "notice" | "bubble";
  voice: number;
  speed: number;
  mic: string;
  speaker: string;
  /** What stops it while it talks: the wake word (safe with speakers) or any speech (headphones). */
  barge_in: "wake" | "any";
  listen_lang: string;
  speak_lang: string;
  quiet_ms: number;
  end_silence: number;
  /** Read every finished chat reply aloud (switched by saying so, or here). */
  read_replies: boolean;
};

export type VoiceStatus = {
  /** Why voice cannot be on this computer, or null. */
  available: string | null;
  helper: boolean;
  models: boolean;
  settingUp: boolean;
  running: boolean;
  state: string;
  muted: boolean;
  devices: { inputs?: string[]; outputs?: string[]; voices?: number } | null;
  error: string;
  settings: VoiceSettings;
  downloadMb: number;
};

export type VoiceEvent = { ev: string; [k: string]: unknown };

/** The default voices' names (Supertonic 3: five female, five male). */
export const VOICE_NAMES = ["F1", "F2", "F3", "F4", "F5", "M1", "M2", "M3", "M4", "M5"];

/** Languages the default voice speaks (Supertonic 3) and the listening model understands (Whisper). */
export const SPEAK_LANGS: [string, string][] = [
  ["en", "English"],
  ["hi", "Hindi"],
  ["ar", "Arabic"],
  ["de", "German"],
  ["es", "Spanish"],
  ["fr", "French"],
  ["id", "Indonesian"],
  ["it", "Italian"],
  ["ja", "Japanese"],
  ["ko", "Korean"],
  ["nl", "Dutch"],
  ["pl", "Polish"],
  ["pt", "Portuguese"],
  ["ru", "Russian"],
  ["tr", "Turkish"],
  ["uk", "Ukrainian"],
  ["vi", "Vietnamese"],
];

export const LISTEN_LANGS: [string, string][] = [
  ["", "Any language (found by itself)"],
  ["bn", "Bangla"],
  ...SPEAK_LANGS,
];

class Voice {
  status = $state<VoiceStatus | null>(null);
  /** idle, listening, waiting (thinking), speaking, muted, setup, starting, off */
  state = $state("off");
  level = $state(0);
  progress = $state<{ done: number; total: number; file: string } | null>(null);
  error = $state("");
  heard = $state("");
  private following = false;
  private handlers = new Set<(e: VoiceEvent) => void>();

  /** Starts following This PC's voice (once per window). */
  async follow(): Promise<void> {
    if (this.following) return;
    this.following = true;
    const channel = new Channel<VoiceEvent>();
    channel.onmessage = (e) => this.handle(e);
    try {
      const st = await callThisPc<VoiceStatus>("voice_follow", { onEvent: channel });
      this.status = st;
      this.state = st.state;
      void onThisPcLinkEnd(() => {
        // The master started again: follow the new one.
        this.following = false;
        setTimeout(() => void this.follow(), 3000);
      });
    } catch (e) {
      this.following = false;
      this.error = plainGate(String(e));
    }
  }

  /** Something that wants every event (the chat's talk, the bubble). Gives back the function that stops it. */
  onEvent(fn: (e: VoiceEvent) => void): () => void {
    this.handlers.add(fn);
    return () => this.handlers.delete(fn);
  }

  private handle(e: VoiceEvent) {
    switch (e.ev) {
      case "setup":
        this.state = "setup";
        this.progress = { done: Number(e.done ?? 0), total: Number(e.total ?? 0), file: String(e.file ?? "") };
        break;
      case "setup_done":
        this.progress = null;
        break;
      case "ready":
        this.state = "idle";
        this.error = "";
        void this.refresh();
        break;
      case "listening":
        this.state = "listening";
        this.heard = "";
        break;
      case "level":
        this.level = Number(e.v ?? 0);
        break;
      case "heard":
        this.state = "waiting";
        this.heard = String(e.text ?? "");
        this.level = 0;
        break;
      case "speaking":
        this.state = "speaking";
        break;
      case "idle":
      case "nothing":
        this.state = "idle";
        this.level = 0;
        break;
      case "muted":
        this.state = e.on ? "muted" : "idle";
        if (this.status) this.status.muted = !!e.on;
        break;
      case "off":
        this.state = "off";
        void this.refresh();
        break;
      case "error":
        this.error = String(e.msg ?? "");
        if (e.fatal) {
          this.state = "off";
          this.progress = null;
          void this.refresh();
        }
        break;
    }
    for (const fn of this.handlers) fn(e);
  }

  async refresh(): Promise<void> {
    try {
      this.status = await callThisPc<VoiceStatus>("voice_status", {});
    } catch (e) {
      this.error = plainGate(String(e));
    }
  }

  get on(): boolean {
    return !!this.status?.settings.on;
  }

  get ready(): boolean {
    return !!this.status?.running && this.state !== "off" && this.state !== "setup" && this.state !== "starting";
  }

  async set(values: Partial<VoiceSettings>): Promise<void> {
    this.error = "";
    try {
      this.status = await callThisPc<VoiceStatus>("voice_set", { values });
      if (values.on === true && !this.status.running) this.state = "setup";
    } catch (e) {
      this.error = plainGate(String(e));
    }
  }

  listen(why: string): Promise<void> {
    return callThisPc<void>("voice_listen", { why });
  }

  speak(text: string, thenListen: boolean, id = String(Date.now())): Promise<void> {
    return callThisPc<void>("voice_speak", { text, thenListen, id });
  }

  stop(): Promise<void> {
    return callThisPc<void>("voice_stop", {});
  }

  mute(on: boolean): Promise<void> {
    return callThisPc<void>("voice_mute", { on });
  }

  /**
   * Whether words said to the voice switch reading the replies aloud on (true) or off (false), or are something else
   * (null). The model reads the meaning, in any language; with no model to ask, the words go to the chat as they are.
   */
  async readSwitch(text: string): Promise<boolean | null> {
    try {
      const { text: a } = await freeDecide(
        "You sort what a user said to their voice assistant. Answer with exactly one word: ON if they ask to have the chat's replies read aloud to them from now on, OFF if they ask to stop reading the replies aloud, NONE for anything else (a question, a task, anything about the project).",
        text,
      );
      const w = a
        .trim()
        .toUpperCase()
        .replace(/[^A-Z]/g, " ")
        .trim()
        .split(/\s+/)[0];
      return w === "ON" ? true : w === "OFF" ? false : null;
    } catch {
      return null;
    }
  }

  tryVoice(): Promise<void> {
    return callThisPc<void>("voice_try", {});
  }
}

export const voice = new Voice();

/** The listening sign the user picked, shown by the main window: the bubble, or a silent notice when Qanuvi is not
 * in front. Gives back the function that stops it. */
export function startListeningSign(isFront: () => boolean): () => void {
  let shown = false;
  return voice.onEvent((e) => {
    const sign = voice.status?.settings.sign ?? "notice";
    const busy = ["wake", "listening", "speech", "heard", "speaking"].includes(e.ev);
    const done = ["idle", "nothing", "off", "muted"].includes(e.ev);
    if (sign === "bubble") {
      if (busy && !shown) {
        shown = true;
        void invoke("voice_bubble", { show: true }).catch(() => {});
      } else if (done && shown) {
        shown = false;
        setTimeout(() => {
          if (!shown) void invoke("voice_bubble", { show: false }).catch(() => {});
        }, 600);
      }
      return;
    }
    if (e.ev === "listening" && !isFront()) {
      shown = true;
      void invoke("voice_notice", { text: "Listening…" }).catch(() => {});
    } else if ((e.ev === "heard" || done) && shown) {
      shown = false;
      void invoke("voice_notice", { text: null }).catch(() => {});
    }
  });
}
