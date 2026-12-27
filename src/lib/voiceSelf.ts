// PLAN-SELF 5: the voice uses the chats' Jagnar tools: the linked machines (list, files), Jagnar's settings (read) and
// the user guide (help) are looked up in This PC's core and the talker answers from what was found; a settings change
// and a command on another machine are asked first and done only on the user's clear spoken yes (the store keeps the
// question and what it is about; voice.svelte.ts selfAnswer).

/** The voice's replies about Jagnar itself. */
export type SelfReply =
  | { do: "machines" }
  | { do: "machine_files"; machine: string; action: FilesAction; path: string; name: string }
  | { do: "help"; question: string }
  | { do: "settings"; key: string }
  | { do: "setting_change"; key: string; value: unknown; say: string }
  | { do: "machine_run"; machine: string; command: string; say: string };

export const SELF_DOS = ["machines", "machine_files", "help", "settings", "setting_change", "machine_run"] as const;
export type SelfDo = (typeof SELF_DOS)[number];

/** The two that change something: asked first, done on the yes. */
export type SelfChange = Extract<SelfReply, { do: "setting_change" | "machine_run" }>;

export const FILES_ACTIONS = ["find", "list", "read"] as const;
export type FilesAction = (typeof FILES_ACTIONS)[number];

/** The route names in the voice log. */
export const SELF_ROUTES: Record<SelfDo, string> = {
  machines: "machines",
  machine_files: "machine files",
  help: "help",
  settings: "settings",
  setting_change: "setting change",
  machine_run: "machine run",
};

/** How long a spoken yes counts after the question. */
export const SELF_YES_MS = 60_000;

/** The most found text the talker gets (a long file is summed up from its start, never read out whole). */
export const SELF_FACTS_MAX = 6000;

/** The rules the voice model gets for these replies (added to VOICE_SYSTEM). */
export const SELF_RULES = `
Jagnar itself ("About Jagnar" below): {"do":"machines"} for the user's linked machines and whether they are online. {"do":"machine_files","machine":"...","action":"find","path":"~","name":"..."} for files on another linked machine (action find: name is a piece of the name, path where to look, "~" = home; list: path is a folder; read: path is one file); files on this computer are "look". {"do":"help","question":"..."} for how something in Jagnar works or how to do it (question in English). {"do":"settings","key":"..."} to tell a Jagnar setting (key like "voice.stay", "voice" or "" for all); opening Settings is "app". {"do":"setting_change","key":"...","value":...,"say":"..."} to change one setting (key as settings shows it, e.g. "voice.stay" for keep listening, "voice.sign" for the listening sign; value of the same kind) and {"do":"machine_run","machine":"...","command":"...","say":"..."} to run a command on a linked machine: say is your yes/no question; nothing is done before the user's yes. When "Found in Jagnar" is given below, answer from it briefly in speech (sum up long text, never read it out whole), never look it up again.`;

const clean = (v: unknown) => (typeof v === "string" ? v.trim() : "");

/** A reply about Jagnar itself, or null when it is none (or lacks what it needs). */
export function selfReplyOf(v: Record<string, unknown>): SelfReply | null {
  const say = clean(v.say);
  const machine = clean(v.machine);
  switch (v.do) {
    case "machines":
      return { do: "machines" };
    case "machine_files": {
      const action = (FILES_ACTIONS as readonly string[]).includes(clean(v.action))
        ? (clean(v.action) as FilesAction)
        : "find";
      const name = clean(v.name);
      const path = clean(v.path) || (action === "read" ? "" : "~");
      if (!machine || (action === "find" && !name) || (action === "read" && !path)) return null;
      return { do: "machine_files", machine, action, path, name };
    }
    case "help": {
      const question = clean(v.question);
      return question ? { do: "help", question } : null;
    }
    case "settings":
      return { do: "settings", key: clean(v.key) };
    case "setting_change": {
      const key = clean(v.key);
      if (!key || v.value === undefined) return null;
      return { do: "setting_change", key, value: v.value, say };
    }
    case "machine_run": {
      const command = clean(v.command);
      return machine && command ? { do: "machine_run", machine, command, say } : null;
    }
    default:
      return null;
  }
}

/** What a reply did, in a few words for the log. */
export function selfLogged(r: SelfReply): string {
  switch (r.do) {
    case "machines":
      return "the linked machines";
    case "machine_files":
      return `${r.action} on ${r.machine}: ${[r.path, r.name].filter(Boolean).join(" ")}`;
    case "help":
      return `help: ${r.question}`;
    case "settings":
      return `setting ${r.key || "all"}`;
    case "setting_change":
      return `change ${r.key} to ${JSON.stringify(r.value)}`;
    case "machine_run":
      return `run on ${r.machine}: ${r.command}`;
  }
}

/** The core command and its arguments for a lookup (nothing changes); null for a change. */
export function selfLookup(r: SelfReply): { cmd: string; args: Record<string, unknown> } | null {
  switch (r.do) {
    case "machines":
      return { cmd: "voice_machines", args: {} };
    case "machine_files":
      return {
        cmd: "voice_machine_files",
        args: { machine: r.machine, action: r.action, path: r.path, name: r.name },
      };
    case "help":
      return { cmd: "voice_help", args: { question: r.question } };
    case "settings":
      return { cmd: "voice_settings_get", args: { key: r.key } };
    default:
      return null;
  }
}

/** The question asked before a change (the talker's own words when it gave them). */
export function changeQuestion(r: SelfChange, plan = ""): string {
  if (r.say) return r.say;
  return r.do === "machine_run"
    ? `Shall I run ${r.command} on ${r.machine}?`
    : `Shall I change ${plan || `${r.key} to ${JSON.stringify(r.value)}`}?`;
}

/** Found text for the talker, cut to SELF_FACTS_MAX with a note. */
export function selfFacts(text: string): string {
  const t = text.trim();
  return t.length > SELF_FACTS_MAX ? `${t.slice(0, SELF_FACTS_MAX)}\n[Cut here: sum up only what is shown.]` : t;
}

/** The found text as the talker's prompt carries it. */
export function selfFactsLine(found: string): string {
  return found
    ? `\nFound in Jagnar for these words (answer from it briefly in speech; sum up long text, never read it out whole; do not look it up again):\n${found}`
    : "";
}
