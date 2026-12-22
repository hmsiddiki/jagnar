/**
 * PLAN-ASSISTANT 6c: the assistant layer's state in the main window. The size comes from the rules in layer.ts; this
 * keeps their inputs (where the user works, a hand pick, its own window, the console) and the title-bar icon's dot.
 */
import { untrack } from "svelte";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import { availableMonitors, getCurrentWindow } from "@tauri-apps/api/window";
import { settings } from "$lib/stores/settings.svelte";
import { runner } from "$lib/stores/runner.svelte";
import { voice } from "$lib/stores/voice.svelte";
import { layout } from "$lib/layout/layout.svelte";
import { ASSISTANT_WINDOW, moveToNextScreen, openAssistantWindow } from "./window.svelte";
import {
  AUTO_FLOAT_AFTER_MS,
  AUTO_FLOAT_COVERED,
  bigFaceShown,
  columnFloatStep,
  CONTENT_SETTLE_MS,
  frontClick,
  contentChange,
  pickAfterOpen,
  layerSize,
  mayAutoFloat,
  miniSpot,
  type LayerSize,
  type WorkPlace,
} from "./layer";
import { invoke } from "@tauri-apps/api/core";
import { listen } from "@tauri-apps/api/event";
import { FLOAT_POS_KEY, FLOAT_WINDOW, readFloatPos, viewAskOf } from "./float";

/** When the main window last lost and got the focus (see frontClick in layer.ts). */
let blurredAt = 0;
let focusedAt = 0;
if (typeof window !== "undefined") {
  window.addEventListener("blur", () => (blurredAt = Date.now()));
  window.addEventListener("focus", () => (focusedAt = Date.now()));
}

function isFrontClick(): boolean {
  const focused = typeof document === "undefined" || document.hasFocus();
  return frontClick(Date.now(), blurredAt, focusedAt, focused);
}

class AssistantLayerState {
  /** A size picked by hand: wins for the rest of the session (null = it follows what goes on). */
  handPick = $state<LayerSize | null>(null);
  /** The Mini was clicked to grow; ends at the next click or key in the plan or console. */
  grown = $state(false);
  /** Shown by hand this session although the setting says off. */
  shownByHand = $state(false);
  /** The assistant's own window is open. */
  ownOpen = $state(false);
  /** PLAN-ASSISTANT 7: the face floats on top of everything (its own small window); the layer hides meanwhile. */
  floatOpen = $state(false);
  used = $state<Record<WorkPlace, number>>({ plan: 0, console: 0 });
  now = $state(Date.now());
  /** The console (terminal panel) is shown: set by the layer, which knows the work pane. */
  consoleShown = $state(true);
  /** A file, picture or page is shown in the work area (set by the work pane): the face steps aside to Mini. */
  viewing = $state(false);
  /** Something happened while the layer was hidden: a dot on the title-bar icon. */
  dot = $state(false);
  monitors = $state(1);
  /** Owner 2026-12-22: the big face fills the whole screen (its toggle button, Esc or the voice leaves it). */
  screenFull = $state(false);
  /** The face floated by itself because the window was hidden; it comes back when the window gets the focus. */
  #autoFloated = false;
  /** The size picked by hand before it floated by itself (given back when it comes back). */
  #pickBefore: LayerSize | null = null;
  /** The face floated because the work column was turned off; the size picked by hand before that. */
  #columnFloated = false;
  #columnPick: LayerSize | null = null;
  #coverTimer: ReturnType<typeof setInterval> | null = null;
  #hiddenSince = 0;
  #started = false;
  /** An own window or a floating face left open (the main window reloaded) is known: see start(). */
  #windowsKnown = $state(false);

  /** A plan run or a voice job ("looking into it") is going on. */
  get busy(): boolean {
    return runner.running || voice.assistantMode === "working";
  }

  get size(): LayerSize {
    return layerSize({
      enabled: settings.value.assistantLayer !== false || this.shownByHand,
      ownWindowOpen: this.ownOpen || this.floatOpen,
      handPick: this.handPick,
      grown: this.grown,
      busy: this.busy,
      consoleShown: this.consoleShown,
      viewing: this.viewing,
      used: this.used,
      now: this.now,
    });
  }

  /** A big face shows somewhere (window, own window, flying): the sidebar's face is plain meanwhile. */
  get bigFaceShown(): boolean {
    return bigFaceShown(this.size, this.ownOpen, this.floatOpen);
  }

  /** The work column shows (as the main page decides: it shows anyway when the agent column is off). */
  get workShown(): boolean {
    return layout.state.workVisible || !(layout.state.agentVisible && settings.value.ai);
  }

  /** What the work area shows (contentKey in layer.ts; undefined until the work pane first looks). */
  #content: string | null | undefined = undefined;
  #firstLook = 0;

  /** The work pane's content changed (any opener: a click, the chat, the voice, a card or chip, a file or picture
   * opened): something opened moves the big face to Mini, nothing left to look at brings it back. */
  seeing(key: string | null): void {
    const t = Date.now();
    if (!this.#firstLook) this.#firstLook = t;
    const change = contentChange(this.#content, key, t - this.#firstLook < CONTENT_SETTLE_MS);
    this.#content = key;
    if (change === "closed") this.viewing = false;
    // what the app put back at start was not opened by anyone: the face shows as before
    else if (change === "start") this.viewing = false;
    else if (change === "opened") this.opened();
  }

  /** Something was opened in the work area (also the view shown already, from a card or chip on the stage). */
  opened(): void {
    this.viewing = true;
    this.grown = false;
    const pick = pickAfterOpen(this.handPick, this.screenFull);
    if (pick !== this.handPick) this.handPick = pick;
  }

  get spot(): "low" | "high" {
    return miniSpot({ consoleShown: this.consoleShown, used: this.used });
  }

  /** The user clicked or typed in the plan or the console: it shrinks out of the way at once. A click that only
   * brings the window forward from the back is not work (owner 2026-12-21: it shrank the big face to the console). */
  worked(place: WorkPlace, click = false): void {
    if (click && isFrontClick()) return;
    const t = Date.now();
    if (this.grown) this.grown = false;
    // a key press each time would be many writes: once a second per place is enough
    if (t - this.used[place] < 1000) return;
    this.now = t;
    this.used = { ...this.used, [place]: t };
  }

  /** The title-bar icon: hides, shows again (as what goes on asks), or brings its own window forward. */
  toggle(): void {
    if (this.floatOpen) return void this.unfloat();
    if (this.ownOpen) return void openAssistantWindow().catch(() => {});
    if (this.size === "hidden") this.show();
    else this.handPick = "hidden";
  }

  show(): void {
    if (this.floatOpen) return;
    if (this.ownOpen) return void openAssistantWindow().catch(() => {});
    this.handPick = null;
    this.shownByHand = settings.value.assistantLayer === false;
  }

  /** A size picked in the layer's own buttons; null gives the choice back to what goes on. */
  pick(size: LayerSize | null): void {
    this.handPick = size;
    if (size && size !== "hidden" && settings.value.assistantLayer === false) this.shownByHand = true;
  }

  /** Floats the face on top of everything, where the user left it last (PLAN-ASSISTANT 7). */
  async float(): Promise<void> {
    if (this.floatOpen) return;
    const at = readFloatPos(localStorage.getItem(FLOAT_POS_KEY));
    await invoke("assistant_float", { show: true, x: at?.x ?? null, y: at?.y ?? null });
    this.floatOpen = true;
    this.handPick = null;
    const w = await WebviewWindow.getByLabel(FLOAT_WINDOW);
    if (w) void w.once("tauri://destroyed", () => (this.floatOpen = false));
  }

  /** Brings the floating face back into the window (closing its window frees its memory). */
  async unfloat(): Promise<void> {
    this.#autoFloated = false;
    this.floatOpen = false;
    this.handPick = null;
    await invoke("assistant_float", { show: false }).catch(() => {});
  }

  /** Hidden everywhere: the floating face closes too. */
  hide(): void {
    if (this.screenFull) void this.fullScreen(false).catch(() => {});
    if (this.floatOpen) void this.unfloat();
    this.handPick = "hidden";
  }

  /** Full screen on or off: the window fills the screen and the face fills the window. */
  async fullScreen(on: boolean): Promise<void> {
    if (on === this.screenFull) return;
    if (on) {
      if (this.floatOpen) await this.unfloat();
      this.handPick = "full";
      if (settings.value.assistantLayer === false) this.shownByHand = true;
    }
    await getCurrentWindow().setFullscreen(on);
    this.screenFull = on;
  }

  grow(): void {
    this.grown = true;
  }

  /** Opens the own window (the layer hides while it is open); `nextScreen` puts it on the other monitor. */
  async openOwn(nextScreen = false): Promise<void> {
    await openAssistantWindow();
    const w = await WebviewWindow.getByLabel(ASSISTANT_WINDOW);
    if (!w) return;
    this.#follow(w);
    if (nextScreen) await moveToNextScreen(w).catch(() => {});
  }

  #follow(w: WebviewWindow): void {
    if (this.ownOpen) return;
    this.ownOpen = true;
    void w.once("tauri://destroyed", () => (this.ownOpen = false));
  }

  /** The voice is talking, listening or working, or a plan runs. */
  get #active(): boolean {
    return this.busy || !["idle", "off", "muted", "setup", "starting"].includes(voice.assistantMode);
  }

  /** While the window is in the back: is it hidden (mostly covered, minimized, on another desktop) long enough? */
  async #checkCover(): Promise<void> {
    if (typeof document !== "undefined" && document.hasFocus()) return this.#stopCover();
    const may = mayAutoFloat({
      setting: settings.value.assistantAutoFloat ?? "busy",
      size: this.size,
      ownOpen: this.ownOpen,
      floatOpen: this.floatOpen,
      busy: this.#active,
    });
    if (!may) return void (this.#hiddenSince = 0);
    // where other windows cannot be known (Wayland): hidden only when the system says so (minimized, fully covered)
    const covered =
      (await invoke<number | null>("window_covered").catch(() => null)) ??
      (document.visibilityState === "hidden" ? 1 : 0);
    if (covered < AUTO_FLOAT_COVERED) return void (this.#hiddenSince = 0);
    const t = Date.now();
    if (!this.#hiddenSince) return void (this.#hiddenSince = t);
    if (t - this.#hiddenSince < AUTO_FLOAT_AFTER_MS || document.hasFocus()) return;
    this.#stopCover();
    this.#pickBefore = this.handPick;
    this.#autoFloated = true;
    await this.float().catch(() => (this.#autoFloated = false));
  }

  #stopCover(): void {
    if (this.#coverTimer) clearInterval(this.#coverTimer);
    this.#coverTimer = null;
    this.#hiddenSince = 0;
  }

  /** The window went to the back: watch whether it gets hidden. */
  #lostFocus(): void {
    if (this.#coverTimer || this.floatOpen) return;
    this.#coverTimer = setInterval(() => void this.#checkCover(), 1000);
  }

  /** The user is back: a face that floated by itself comes back into the window, as it was. */
  #gotFocus(): void {
    this.#stopCover();
    if (!this.#autoFloated) return;
    this.#autoFloated = false;
    if (!this.floatOpen) return;
    const pick = this.#pickBefore;
    // the work column was turned off meanwhile: it stays floating until the column comes back
    if (!this.workShown) {
      this.#columnFloated = true;
      this.#columnPick = pick;
      return;
    }
    void this.unfloat().then(() => (this.handPick = pick));
  }

  #columnChanged(shown: boolean, wasShown: boolean): void {
    const step = columnFloatStep({
      workShown: shown,
      wasShown,
      size: this.size,
      ownOpen: this.ownOpen,
      floatOpen: this.floatOpen,
      columnFloated: this.#columnFloated,
    });
    if (step === "float") {
      this.#columnPick = this.handPick;
      this.#columnFloated = true;
      void this.float().catch(() => (this.#columnFloated = false));
    } else if (step === "back") {
      const pick = this.#columnPick;
      this.#columnFloated = false;
      void this.unfloat().then(() => (this.handPick = pick));
    } else if (shown) this.#columnFloated = false;
  }

  /** Main window, once: the clock for "a while ago", the dot, an own window left open, the monitors, the voice. */
  start(): void {
    if (this.#started) return;
    this.#started = true;
    setInterval(() => (this.now = Date.now()), 15_000);
    // owner 2026-12-22: hidden behind other apps, the big face floats; back in Jagnar, it comes back
    window.addEventListener("blur", () => this.#lostFocus());
    window.addEventListener("focus", () => this.#gotFocus());
    document.addEventListener("visibilitychange", () => {
      if (document.visibilityState === "hidden") this.#lostFocus();
    });
    // full screen: Esc leaves it; leaving it another way (the system's own button) is noticed
    window.addEventListener("keydown", (e) => {
      if (e.key === "Escape" && this.screenFull) void this.fullScreen(false).catch(() => {});
    });
    window.addEventListener("resize", () => {
      if (!this.screenFull) return;
      void getCurrentWindow()
        .isFullscreen()
        .then((f) => {
          if (!f) this.screenFull = false;
        })
        .catch(() => {});
    });
    const ownLook = WebviewWindow.getByLabel(ASSISTANT_WINDOW)
      .then((w) => w && this.#follow(w))
      .catch(() => {});
    // the floating face asks too (its Hide button)
    void listen<string>("assistant-view-ask", (e) => {
      voice.viewAsk = { view: viewAskOf({ view: e.payload }), at: Date.now() };
    }).catch(() => {});
    // a face left floating (the main window was reloaded): the layer stays hidden until it comes back
    const floatLook = WebviewWindow.getByLabel(FLOAT_WINDOW)
      .then((w) => {
        if (!w) return;
        this.floatOpen = true;
        void w.once("tauri://destroyed", () => (this.floatOpen = false));
      })
      .catch(() => {});
    // the work column's check waits until an own window or a floating face left open is known
    void Promise.all([ownLook, floatLook]).then(() => (this.#windowsKnown = true));
    void availableMonitors()
      .then((m) => (this.monitors = m.length))
      .catch(() => {});
    $effect.root(() => {
      let first = true;
      $effect(() => {
        // what counts as "something happened": a new line, a plan run's change, the voice starting a job
        void voice.lines.length;
        void runner.run?.status;
        void runner.run?.steps.filter((s) => s.status === "done").length;
        void voice.assistantMode;
        if (first) return void (first = false);
        untrack(() => {
          if (this.size === "hidden" && !this.ownOpen) this.dot = true;
        });
      });
      $effect(() => {
        if (this.size !== "hidden" || this.ownOpen) this.dot = false;
      });
      // owner 2026-12-22: the work column turned off takes the face out as the floating head; on again, it comes back
      // the app started with the column off counts as turning it off (owner 2026-12-22)
      let wasShown = true;
      $effect(() => {
        const shown = this.workShown;
        if (!this.#windowsKnown) return;
        untrack(() => this.#columnChanged(shown, wasShown));
        wasShown = shown;
      });
      // the voice asked to show, hide, float or bring back the assistant ("show yourself", "hide", "float", "come back")
      $effect(() => {
        const ask = voice.viewAsk;
        if (!ask) return;
        untrack(() => {
          if (ask.view === "hide") this.hide();
          else if (ask.view === "fullscreen") void this.fullScreen(true).catch(() => {});
          else if (ask.view === "window") void this.fullScreen(false).catch(() => {});
          else if (ask.view === "compact") {
            if (this.screenFull) void this.fullScreen(false).catch(() => {});
            this.pick("mini");
          } else if (ask.view === "big") this.pick("full");
          else if (ask.view === "float") void this.float().catch(() => {});
          else if (ask.view === "back") void this.unfloat();
          else if (this.floatOpen) return;
          else this.show();
        });
      });
    });
  }
}

export const assistantLayer = new AssistantLayerState();
