/**
 * PLAN-ASSISTANT 6c: the assistant layer's state in the main window. The size comes from the rules in layer.ts; this
 * keeps their inputs (where the user works, a hand pick, its own window, the console) and the title-bar icon's dot.
 */
import { untrack } from "svelte";
import { WebviewWindow } from "@tauri-apps/api/webviewWindow";
import { availableMonitors } from "@tauri-apps/api/window";
import { settings } from "$lib/stores/settings.svelte";
import { runner } from "$lib/stores/runner.svelte";
import { voice } from "$lib/stores/voice.svelte";
import { ASSISTANT_WINDOW, moveToNextScreen, openAssistantWindow } from "./window.svelte";
import { layerSize, miniSpot, type LayerSize, type WorkPlace } from "./layer";

class AssistantLayerState {
  /** A size picked by hand: wins for the rest of the session (null = it follows what goes on). */
  handPick = $state<LayerSize | null>(null);
  /** The Mini was clicked to grow; ends at the next click or key in the plan or console. */
  grown = $state(false);
  /** Shown by hand this session although the setting says off. */
  shownByHand = $state(false);
  /** The assistant's own window is open. */
  ownOpen = $state(false);
  used = $state<Record<WorkPlace, number>>({ plan: 0, console: 0 });
  now = $state(Date.now());
  /** The console (terminal panel) is shown: set by the layer, which knows the work pane. */
  consoleShown = $state(true);
  /** Something happened while the layer was hidden: a dot on the title-bar icon. */
  dot = $state(false);
  monitors = $state(1);
  #started = false;

  /** A plan run or a voice job ("looking into it") is going on. */
  get busy(): boolean {
    return runner.running || voice.assistantMode === "working";
  }

  get size(): LayerSize {
    return layerSize({
      enabled: settings.value.assistantLayer !== false || this.shownByHand,
      ownWindowOpen: this.ownOpen,
      handPick: this.handPick,
      grown: this.grown,
      busy: this.busy,
      consoleShown: this.consoleShown,
      used: this.used,
      now: this.now,
    });
  }

  get spot(): "low" | "high" {
    return miniSpot({ consoleShown: this.consoleShown, used: this.used });
  }

  /** The user clicked or typed in the plan or the console: it shrinks out of the way at once. */
  worked(place: WorkPlace): void {
    const t = Date.now();
    if (this.grown) this.grown = false;
    // a key press each time would be many writes: once a second per place is enough
    if (t - this.used[place] < 1000) return;
    this.now = t;
    this.used = { ...this.used, [place]: t };
  }

  /** The title-bar icon: hides, shows again (as what goes on asks), or brings its own window forward. */
  toggle(): void {
    if (this.ownOpen) return void openAssistantWindow().catch(() => {});
    if (this.size === "hidden") this.show();
    else this.handPick = "hidden";
  }

  show(): void {
    if (this.ownOpen) return void openAssistantWindow().catch(() => {});
    this.handPick = null;
    this.shownByHand = settings.value.assistantLayer === false;
  }

  /** A size picked in the layer's own buttons; null gives the choice back to what goes on. */
  pick(size: LayerSize | null): void {
    this.handPick = size;
    if (size && size !== "hidden" && settings.value.assistantLayer === false) this.shownByHand = true;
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

  /** Main window, once: the clock for "a while ago", the dot, an own window left open, the monitors, the voice. */
  start(): void {
    if (this.#started) return;
    this.#started = true;
    setInterval(() => (this.now = Date.now()), 15_000);
    void WebviewWindow.getByLabel(ASSISTANT_WINDOW)
      .then((w) => w && this.#follow(w))
      .catch(() => {});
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
      // the voice asked to show or hide the assistant ("show yourself", "hide")
      $effect(() => {
        const ask = voice.viewAsk;
        if (!ask) return;
        untrack(() => (ask.show ? this.show() : (this.handPick = "hidden")));
      });
    });
  }
}

export const assistantLayer = new AssistantLayerState();
