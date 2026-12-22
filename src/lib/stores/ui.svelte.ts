import { panel } from "./panel.svelte";
import { layout } from "$lib/layout/layout.svelte";

/** What the work pane shows and which overlays are open. */
export type WorkView = "editor" | "preview" | "plan" | "search" | "diff" | "inbox" | "organiser";

/** Where a link can lead: a view of the work area, or a part of the settings page. */
export type Place = WorkView | "agents" | "servers" | "memory" | "account" | "tasks" | "reminders" | "mac";

/** The tabs of the Organiser page (PLAN-VOICE-HANDS 28, owner 2026-12-22). */
export type OrganiserTab = "today" | "reminders" | "tasks";

/** The parts of the settings page (15h). */
export type SettingsTab =
  | "agents"
  | "models"
  | "team"
  | "servers"
  | "memory"
  | "organiser"
  | "backups"
  | "account"
  | "layout"
  | "appearance"
  | "languages"
  | "startup"
  | "notifications"
  | "voice"
  | "updates"
  | "mac";

/** Views that used to be pages in the work area: they open the settings page now. */
const SETTINGS_VIEWS: Record<string, SettingsTab> = {
  agents: "agents",
  servers: "servers",
  memory: "memory",
  account: "account",
  mac: "mac",
};

class UiStore {
  view = $state<WorkView>("editor");
  quickOpen = $state(false);
  /** Text the "Go to" box opens with ("#" project symbols, "@" file symbols). */
  quickOpenText = $state("");
  /** When set, "Go to file" hands the chosen path here instead of opening it (for example to mention it to the agent). */
  pickFile = $state<((path: string) => void) | null>(null);
  /** Project whose settings dialog is open. */
  settingsFor = $state<string | null>(null);
  section = $state("home");

  /** The Organiser page's open tab (PLAN-VOICE-HANDS 28, owner 2026-12-22). */
  organiserTab = $state<OrganiserTab>("today");
  /**
   * The Organiser's project filter, kept while the app is open: "all", "none" (not in a project) or a project id
   * (PLAN-VOICE-HANDS 29, owner 2026-12-22).
   */
  organiserProject = $state<string>("all");
  /**
   * A task or reminder the Organiser should open in its form: an id, or "new" (with the filter's project). The list
   * of its kind takes it and clears it (PLAN-VOICE-HANDS 29).
   */
  organiserEdit = $state<string | null>(null);

  /** The settings page, open at this part; null: closed. */
  settings = $state<SettingsTab | null>(null);

  /** Shows a view of the work area; the former settings views open the settings page instead. */
  show(view: Place): void {
    // Tasks and Reminders have their own Organiser page, not a part of the settings (PLAN-VOICE-HANDS 28).
    if (view === "tasks" || view === "reminders") {
      this.openOrganiser(view);
      return;
    }
    const tab = SETTINGS_VIEWS[view];
    if (tab) {
      this.openSettings(tab);
      return;
    }
    if (view === "inbox") {
      this.inboxOpen = true;
      return;
    }
    this.settings = null;
    if (view === "search") {
      // Search lives in the project panel now.
      panel.show("search");
      panel.focusSearch++;
      this.searchWanted++;
      return;
    }
    // A maximised terminal hides the work area: it steps back so what was asked for shows (as VS Code does).
    if (layout.state.terminalMaximized) layout.toggleTerminalMaximized();
    this.view = view as WorkView;
  }

  /** The Inbox drop-down from the sidebar. */
  inboxOpen = $state(false);
  /** The Inbox item a clicked desktop notification opened (shown and marked for a moment). */
  inboxFocus = $state<string | null>(null);
  /** Goes up when search was asked for: the work area shows the project panel. */
  searchWanted = $state(0);
  /** A1 part 2: a machine the voice asked to show (id null: This PC); the switcher takes it as a click on it. */
  machineWanted = $state<{ id: string | null } | null>(null);
  /** A1 part 2: the voice asked to start or resume a run: the plan view opens its Run settings (Start stays a click). */
  runWanted = $state(false);

  /** Opens the Organiser page at a tab and closes the settings page. */
  openOrganiser(tab: OrganiserTab = this.organiserTab): void {
    this.organiserTab = tab;
    this.show("organiser");
  }

  openSettings(tab: SettingsTab = "agents"): void {
    this.settings = tab;
  }

  closeSettings(): void {
    this.settings = null;
  }
}

export const ui = new UiStore();
