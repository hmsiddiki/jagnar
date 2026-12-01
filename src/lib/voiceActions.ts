// A1: what the voice can do in the app. The model gets this list in its prompt and picks one by meaning, in any
// language ({"do":"app","action":"settings:voice","say":"..."}); the window runs it with the same calls its buttons
// make. A name that is not on the list does nothing (the model is told so and answers instead).
import { ui, type SettingsTab, type WorkView } from "$lib/stores/ui.svelte";
import { projects } from "$lib/stores/projects.svelte";
import { voice } from "$lib/stores/voice.svelte";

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
    ...VIEWS.map(([id, what]) => `view:${id}: show ${what}`),
    ...projects.list.filter((p) => !p.missing).map((p) => `project:${p.id}: open the project "${p.name}"`),
  ];
  return lines.join("\n");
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
    return true;
  }
  return false;
}
