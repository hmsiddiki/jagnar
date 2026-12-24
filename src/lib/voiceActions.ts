// A1: what the voice can do in the app. The model gets this list in its prompt and picks one by meaning, in any
// language ({"do":"app","action":"settings:voice","say":"..."}); the window runs it with the same calls its buttons
// make. A name that is not on the list does nothing (the model is told so and answers instead).
import { ui, type SettingsTab, type WorkView } from "$lib/stores/ui.svelte";
import { projects } from "$lib/stores/projects.svelte";
import { voice } from "$lib/stores/voice.svelte";
import { displayName, masters, parentOf } from "$lib/stores/masters.svelte";
import { switcher } from "$lib/stores/switcher.svelte";
import { runner } from "$lib/stores/runner.svelte";
import type { ViewAsk } from "$lib/assistant/float";

const SETTINGS: [SettingsTab, string][] = [
  ["agents", "Agents (the coding agents and how they run)"],
  ["models", "Models and providers"],
  ["team", "Team"],
  ["servers", "Servers (other computers, pairing, remote access)"],
  ["memory", "Memory"],
  ["backups", "Backups"],
  ["account", "Account (sign in or out)"],
  ["layout", "Layout"],
  ["appearance", "Appearance (theme, colours, fonts)"],
  ["languages", "Languages (code languages)"],
  ["startup", "Start-up"],
  ["notifications", "Notifications"],
  ["voice", "Voice (this assistant: wake word, voice, microphone)"],
  ["updates", "Updates"],
];

/** PLAN-ASSISTANT 7: Jagnar's own face: shown in the window, hidden, floating on top of everything, or back. */
const ASSISTANT: [ViewAsk, string][] = [
  ["show", "show yourself (Jagnar's face and the conversation in the window)"],
  ["hide", "hide yourself (Jagnar's face goes out of sight)"],
  ["float", "float your face on top of everything, outside the window (over other apps)"],
  ["back", "come back into the window (the floating face goes back in)"],
  ["fullscreen", "fill the whole screen with your face (full screen)"],
  ["window", "leave full screen (back to the normal window)"],
  ["compact", "make yourself small (a small corner card in the window)"],
  ["big", "make yourself big again (the whole right side of the window)"],
];

const VIEWS: [WorkView, string][] = [
  ["editor", "the code editor"],
  ["preview", "the preview of the project's site or app"],
  ["plan", "the project's plan"],
  ["search", "search in the project"],
  ["diff", "the changes (what was changed in the project)"],
  ["inbox", "the Inbox (questions and messages waiting for the user)"],
];

/** The actions as lines for the model's prompt: "id: what it opens". */
export function actionsForVoice(): string {
  const lines = [
    ...SETTINGS.map(([id, what]) => `settings:${id}: open Settings at ${what}`),
    "settings: open Settings",
    "settings_close: close Settings",
    "hearing:local: hear the user with this computer's own listener (no key, offline)",
    "hearing:groq: hear the user online with Groq (the user's own key)",
    "hearing:deepgram: hear the user online with Deepgram (the user's own key)",
    "listening:stay: keep listening for a long conversation (no Hey Jagnar needed, quiet does not end it) until the user says stop",
    "listening:normal: stop keeping listening; wait for Hey Jagnar again",
    "organiser:today: open the Organiser at Today (what is due and running)",
    "organiser:reminders: open the Organiser at the user's reminders",
    "organiser:tasks: open the Organiser at the tasks (jobs Jagnar does by itself, now, later or again and again)",
    ...VIEWS.map(([id, what]) => `view:${id}: show ${what}`),
    ...projects.list.filter((p) => !p.missing).map((p) => `project:${p.id}: open the project "${p.name}"`),
    // A1 part 2: the machines in the switcher (connected first when needed, as a click there does).
    `machine:this: show This PC (this computer)${switcher.shown === null ? " (shown now)" : ""}`,
    ...masters.tree.map(
      ({ m }) =>
        `machine:${m.id}: show the machine "${parentOf(m.id) ? masters.route(m.id) : displayName(m)}"${switcher.shown === m.id ? " (shown now)" : ""}`,
    ),
    ...ASSISTANT.map(([id, what]) => `assistant:${id}: ${what}`),
    (voice.live?.state ?? "off") === "off"
      ? "live:on: start live mode (watch my screen): Jagnar hears the user and watches the screen through Google Gemini Live until stopped"
      : "live:off: stop live mode (stop watching my screen)",
    ...runLines(),
  ];
  return lines.join("\n");
}

/** A1 part 2: the open project's plan run. Starting only opens its settings; Start stays the user's own click. */
function runLines(): string[] {
  if (runner.running)
    return [
      "run:pause: pause the plan run going on now (the step in hand finishes, then it waits)",
      "run:stop: stop the plan run going on now (the edit in hand is finished first; it can be resumed later)",
    ];
  const p = projects.current;
  return p && !p.missing
    ? ["run:open: start or resume the open project's plan run (opens its Run settings; the user presses Start)"]
    : [];
}

/** Runs one action from the list; false when there is no such action. */
export function runVoiceAction(action: string): boolean {
  const [kind, arg = ""] = action.split(/:(.*)/s, 2);
  if (kind === "settings" && !arg) {
    ui.openSettings();
    return true;
  }
  if (kind === "settings") {
    const tab = SETTINGS.find(([id]) => id === arg)?.[0];
    if (!tab) return false;
    ui.openSettings(tab);
    return true;
  }
  if (kind === "organiser") {
    if (arg !== "today" && arg !== "reminders" && arg !== "tasks") return false;
    ui.closeSettings();
    ui.openOrganiser(arg);
    return true;
  }
  if (kind === "hearing") {
    const online = arg === "local" ? "" : arg;
    if (online !== "" && online !== "groq" && online !== "deepgram") return false;
    void voice.set({ online });
    return true;
  }
  if (kind === "listening") {
    if (arg !== "stay" && arg !== "normal") return false;
    void voice.set({ stay: arg === "stay" });
    return true;
  }
  if (kind === "settings_close") {
    ui.closeSettings();
    return true;
  }
  if (kind === "view") {
    const view = VIEWS.find(([id]) => id === arg)?.[0];
    if (!view) return false;
    ui.show(view);
    return true;
  }
  if (kind === "project") {
    const p = projects.list.find((x) => x.id === arg && !x.missing);
    if (!p) return false;
    ui.closeSettings();
    projects.select(p.id);
    // Live check 2026-12-22: a project the voice opened is one it may add reminders and notes about in this talk.
    voice.knowOpened(p.id, p.name);
    return true;
  }
  if (kind === "machine") {
    const id = arg === "this" ? null : arg;
    if (id !== null && !masters.find(id)) return false;
    ui.closeSettings();
    ui.machineWanted = { id };
    return true;
  }
  if (kind === "assistant") {
    const view = ASSISTANT.find(([id]) => id === arg)?.[0];
    if (!view) return false;
    voice.viewAsk = { view, at: Date.now() };
    return true;
  }
  if (kind === "live") {
    if (arg === "on") {
      // The first time the one-time notice shows; the user's yes there starts it.
      // The notice is on the face: shown when hidden.
      if (voice.live.state === "off")
        void voice.startLive().then(() => {
          if (voice.liveNoticeAsk) voice.viewAsk = { view: "show", at: Date.now() };
        });
      return true;
    }
    if (arg === "off") {
      if (voice.live.state === "off" && !voice.liveNoticeAsk) return false;
      void voice.stopLive().catch(() => {});
      return true;
    }
    return false;
  }
  if (kind === "run") {
    if (arg === "pause" || arg === "stop") {
      if (!runner.running) return false;
      if (arg === "pause") runner.pause();
      else runner.stop();
      return true;
    }
    if (arg !== "open" || runner.running) return false;
    ui.closeSettings();
    ui.show("plan");
    ui.runWanted = true;
    // A project without a plan file: nothing opens, and the wish is not kept for later.
    setTimeout(() => (ui.runWanted = false), 5000);
    return true;
  }
  return false;
}
