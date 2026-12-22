/**
 * Tasks and reminders (T1, T2; docs/PLAN-TASKS.md): the shown machine's own list. Each machine's master keeps and runs
 * its tasks with no window (the screen is a viewer), so this store only shows the shown machine's list and sends what
 * is done to it there. It follows the list's changes (a run starting or ending, a snooze from the Inbox) through the
 * master's `tasks_watch` stream.
 */
import { Channel } from "@tauri-apps/api/core";
import { callOn, onThisPcLinkEnd, shownMachine } from "$lib/remote";
import { errorText } from "$lib/api";
import { gate } from "./gate.svelte";

export type Job =
  | { kind: "remind"; text: string }
  | { kind: "command"; command: string; minutes?: number }
  /** T3: a project's plan, run as the terminal starts it (several in a row are a plan list). */
  | { kind: "plan"; projectId: string; file: string; steps?: string; budget?: number; check?: boolean }
  /** T3: agent work said in words, done by the agent alone under the run rules (no plan); projectId "" = no project. */
  | { kind: "agent"; projectId: string; prompt: string; budget?: number }
  /**
   * K5: a job on the machine's screen; `skill`: a skill's name; `steps`: this task's own training. `offscreen`: in
   * Jagnar's own headless browser instead (web pages only, its own kept sign-ins; never asks first, never waits).
   */
  | { kind: "screen"; goal: string; skill?: string; steps?: string; offscreen?: boolean };

/** One line for a job in the list: the command, "plan PLAN.md 2-4", or the agent words' first line. */
export function jobText(j: Job): string {
  switch (j.kind) {
    case "command":
      return j.command;
    case "plan":
      return `plan ${j.file}${j.steps ? ` (steps ${j.steps})` : ""}`;
    case "screen": {
      const line = j.goal.split(/\r?\n/)[0] ?? "";
      const how = j.skill ? ` (skill: ${j.skill})` : j.steps ? " (own steps)" : "";
      return `${j.offscreen ? "off-screen" : "screen"}${how}: ${line.length > 80 ? `${line.slice(0, 79)}…` : line}`;
    }
    case "agent": {
      const line = j.prompt.split("\n")[0] ?? "";
      return `agent: ${line.length > 80 ? `${line.slice(0, 79)}…` : line}`;
    }
    default:
      return "";
  }
}

export type Schedule =
  | { kind: "once"; at: number }
  | { kind: "every"; minutes: number; from: number }
  | { kind: "daily"; time: string; days: number[] }
  | { kind: "manual" };

export interface Task {
  id: string;
  kind: "task" | "reminder";
  title: string;
  projectId: string | null;
  jobs: Job[];
  schedule: Schedule;
  /** A time missed while the machine was off: run once when it is back, or skip to the next time. */
  missed: "once" | "skip";
  tell: string[];
  state: "on" | "paused" | "done";
  nextAt: number | null;
  lastAt: number | null;
  lastOk: boolean | null;
  lastText: string;
  createdAt: number;
  updatedAt: number;
  running: boolean;
  /** Where it came from: "voice" when the voice added it; "" or absent otherwise (PLAN-VOICE-HANDS 29). */
  from?: string;
}

export interface NewTask {
  kind: "task" | "reminder";
  title?: string;
  projectId?: string | null;
  jobs: Job[];
  schedule: Schedule;
  missed?: "once" | "skip";
  /** "banner" always; "email" and "sms" are sent by the master when set up there. */
  tell?: string[];
  /** "voice" when the voice adds it (PLAN-VOICE-HANDS 29). */
  from?: string;
}

/** Email and SMS on a machine (notify_send.rs). Secret values never come back: only which are kept. */
export interface Sending {
  email: { host: string; port: number; security: "starttls" | "tls" | "none"; user: string; from: string; to: string };
  sms: {
    kind: "" | "twilio" | "http";
    to: string;
    twilioSid: string;
    twilioFrom: string;
    url: string;
    method: "GET" | "POST";
    numberKey: string;
    messageKey: string;
    params: { key: string; value: string; secret: boolean }[];
  };
}

export interface SendingShown {
  sending: Sending;
  /** Secret names kept on the machine: smtp_password, twilio_token, param:<key>. */
  kept: string[];
  emailReady: boolean;
  smsReady: boolean;
}

/** T4: a master's start at boot (master_service.rs). */
export interface ServiceState {
  /**
   * How it starts at boot: a systemd user unit or crontab @reboot (Linux), a Task Scheduler task (Windows), a
   * LaunchDaemon (macOS); "signin": an older master there that only starts when the owner signs in.
   */
  way: "systemd" | "cron" | "task" | "launchd" | "signin";
  on: boolean;
  /** Set to start at boot (on Linux, linger may still be off). */
  set: boolean;
  linger: boolean | null;
  platform: "linux" | "windows" | "macos";
  note: string;
}

export interface TaskRun {
  id: string;
  taskId: string;
  startedAt: number;
  endedAt: number | null;
  ok: boolean | null;
  late: boolean;
  by: "timer" | "now" | "skipped";
  report: { job: string; ok: boolean; text: string }[];
}

const DAY_NAMES = ["Mon", "Tue", "Wed", "Thu", "Fri", "Sat", "Sun"];

/** "every 12 h", "daily 09:00", "09:00 Mon, Fri", "once", "when asked". */
export function whenText(s: Schedule): string {
  switch (s.kind) {
    case "every":
      if (s.minutes % 1440 === 0) return `every ${s.minutes / 1440} d`;
      if (s.minutes % 60 === 0) return `every ${s.minutes / 60} h`;
      return `every ${s.minutes} min`;
    case "daily":
      return s.days.length ? `${s.time} ${s.days.map((d) => DAY_NAMES[d - 1]).join(", ")}` : `daily ${s.time}`;
    case "once":
      return "once";
    default:
      return "when asked";
  }
}

/** "17:00" today, "Thu 4 Dec 17:00" another day. */
export function clockText(ms: number, now = Date.now()): string {
  const d = new Date(ms);
  const time = d.toLocaleTimeString([], { hour: "2-digit", minute: "2-digit", hour12: false });
  if (d.toDateString() === new Date(now).toDateString()) return time;
  const day = d.toLocaleDateString([], { weekday: "short", day: "numeric", month: "short" });
  return `${day} ${time}`;
}

/** The value of a datetime-local box for a time (local). */
export function localInput(ms: number): string {
  const d = new Date(ms);
  const p = (n: number) => String(n).padStart(2, "0");
  return `${d.getFullYear()}-${p(d.getMonth() + 1)}-${p(d.getDate())}T${p(d.getHours())}:${p(d.getMinutes())}`;
}

class TasksStore {
  /** The shown machine's tasks and reminders. */
  list = $state<Task[]>([]);
  error = $state("");
  loaded = $state(false);
  /** The machine the list is of (null: This PC). */
  #machine: string | null = null;
  /** Machines whose changes are followed (a stream ends with the connection). */
  #following = new Set<string>();
  #relinks = false;

  get reminders(): Task[] {
    return this.list.filter((t) => t.kind === "reminder");
  }

  get tasks(): Task[] {
    return this.list.filter((t) => t.kind === "task");
  }

  /** Tasks whose last run failed (and are still on or paused): the sidebar's count. */
  get failing(): number {
    return this.tasks.filter((t) => t.lastOk === false && t.state !== "done").length;
  }

  #call<T>(cmd: string, args: Record<string, unknown> = {}): Promise<T> {
    return callOn<T>(this.#machine, cmd, args);
  }

  /** Shows the shown machine's list and follows its changes. */
  async show(): Promise<void> {
    const machine = shownMachine();
    this.#machine = machine;
    const key = machine ?? "";
    if (!this.#relinks) {
      this.#relinks = true;
      // This PC's master restarted: its stream ended, so it is followed again.
      void onThisPcLinkEnd(() => {
        this.#following.delete("");
        if (this.#machine === null) void this.show();
      });
    }
    if (!this.#following.has(key)) {
      this.#following.add(key);
      const events = new Channel<unknown>();
      events.onmessage = () => {
        if (this.#machine === machine) void this.refresh();
      };
      try {
        const got = await callOn<Task[]>(machine, "tasks_watch", { onEvent: events });
        if (this.#machine === machine) this.#set(got);
        return;
      } catch (e) {
        this.#following.delete(key);
        // An older master has no tasks: it says so as an empty list.
        if (this.#machine === machine) {
          this.list = [];
          this.error = errorText(e).includes("does not know")
            ? "This machine's Jagnar is older: update it for tasks."
            : errorText(e);
        }
        return;
      }
    }
    await this.refresh();
  }

  /** The machine's connection ended: it is followed again when it is shown next. */
  dropMachine(machine: string): void {
    this.#following.delete(machine);
  }

  #set(list: Task[]): void {
    this.list = list;
    this.error = "";
    this.loaded = true;
  }

  async refresh(): Promise<void> {
    const machine = this.#machine;
    try {
      const got = await this.#call<Task[]>("tasks_list");
      if (this.#machine === machine) this.#set(got);
    } catch (e) {
      if (this.#machine === machine) this.error = errorText(e);
    }
  }

  async #act<T>(cmd: string, args: Record<string, unknown>): Promise<T | null> {
    try {
      const out = await this.#call<T>(cmd, args);
      this.error = "";
      await this.refresh();
      return out;
    } catch (e) {
      // Tasks need sign-in (gate.rs): the sign-in is offered; the page says why too.
      gate.ask(e);
      this.error = errorText(e);
      return null;
    }
  }

  add(task: NewTask): Promise<Task | null> {
    return this.#act<Task>("tasks_add", { task });
  }

  update(id: string, task: NewTask): Promise<Task | null> {
    return this.#act<Task>("tasks_update", { id, task });
  }

  setOn(id: string, on: boolean): Promise<Task | null> {
    return this.#act<Task>(on ? "tasks_resume" : "tasks_pause", { id });
  }

  remove(id: string): Promise<boolean | null> {
    return this.#act<boolean>("tasks_remove", { id });
  }

  /** Runs it now; false when it is still running from before. */
  runNow(id: string): Promise<boolean | null> {
    return this.#act<boolean>("tasks_run_now", { id });
  }

  /** Whether the shown machine's master starts when its machine starts (T4; null: an older Jagnar there). */
  service(): Promise<ServiceState | null> {
    return callOn<ServiceState>(shownMachine(), "tasks_service_get", {}).catch(() => null);
  }

  setService(on: boolean): Promise<ServiceState> {
    return callOn<ServiceState>(shownMachine(), "tasks_service_set", { on });
  }

  /**
   * Restarts the shown Mac from afar with its password (sent once over the link, never kept): with FileVault on it
   * unlocks once by itself and comes back with nobody signed in.
   */
  restartMac(password: string): Promise<{ restarting: boolean; note: string }> {
    return callOn(shownMachine(), "tasks_restart", { password });
  }

  /** Stops a running task (T4): its current job ends, the rest do not run. False when it was not running. */
  stop(id: string): Promise<boolean | null> {
    return this.#act<boolean>("tasks_stop", { id });
  }

  runs(id: string): Promise<TaskRun[]> {
    return this.#call<TaskRun[]>("tasks_runs", { id, limit: 20 }).catch(() => []);
  }

  /** The shown machine's email and SMS set-up (null: an older Jagnar there). */
  sending(): Promise<SendingShown | null> {
    return callOn<SendingShown>(shownMachine(), "tasks_sending_get", {}).catch(() => null);
  }

  saveSending(sending: Sending, secrets: Record<string, string>, forget: string[]): Promise<SendingShown> {
    return callOn<SendingShown>(shownMachine(), "tasks_sending_set", { sending, secrets, forget });
  }

  /** Sends a test message one way ("email" or "sms"); the answer says what the service said. */
  testSending(way: "email" | "sms"): Promise<string> {
    return callOn<string>(shownMachine(), "tasks_sending_test", { way });
  }
}

export const tasks = new TasksStore();
