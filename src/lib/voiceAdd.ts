// PLAN-VOICE-HANDS 26 (owner 2026-12-22): the voice does things about what it found, the way a chat does: a memory
// note suggestion (it waits for Keep on the Memory page, never kept by itself), a reminder, a simple task (a name, what
// to do, when), and a plan handed to the worker. Adding is low risk: no yes is asked, the voice says what it added and
// "no, remove it" takes the last one back. A task that runs on a schedule or works on another machine asks one clear
// yes first (step 4's level 1). The voice never writes plans itself: the worker does, in the found project.

import type { NewTask, Schedule, Task } from "$lib/stores/tasks.svelte";
import { findKey, type FoundItem } from "$lib/voiceFind";

/** The voice's replies that add something, take the last one back, or hand a plan to the worker. */
export type AddReply =
  | { do: "note_add"; about: string; title: string; body: string; say: string }
  | ({ do: "remind"; about: string; text: string; at: string; repeat: string; say: string } & Placed)
  | ({
      do: "task_add";
      about: string;
      title: string;
      what: string;
      at: string;
      repeat: string;
      elsewhere: boolean;
      say: string;
    } & Placed)
  | { do: "plan"; about: string; job: string; say: string }
  | { do: "take_back"; say: string }
  | { do: "place"; about: string; say: string };

/**
 * PLAN-VOICE-HANDS 30 (owner 2026-12-22): where a reminder or task goes, as the judge decided it by meaning. `place`
 * "ask" = it could go either way, so the user is asked once; `place_kind` is the judge's short English name for the
 * kind of thing ("family birthday"), the key the user's answer is learned under. Both are left out when not given.
 */
export type Placed = { place?: "ask"; place_kind?: string };

export const ADD_DOS = ["note_add", "remind", "task_add", "plan", "take_back", "place"] as const;

/** What the voice added in this talk, so "no, remove it" can take it back. */
export type Added = { kind: "note" | "reminder" | "task"; id: string; title: string };

/** How long a spoken yes counts after the question (step 5). */
export const ADD_YES_MS = 30_000;

/** The rules the voice model gets for these replies (added to VOICE_SYSTEM). */
export const ADD_RULES = `
{"do":"note_add","about":"...","title":"...","body":"...","say":"..."} when the user wants something kept in their memory (remember this, note that, keep in mind): it is only suggested, the user keeps it on the Memory page. about is the exact name of a project from "Found just now" or "Known in this talk" when the note is about that project, or "me" when it is about the user; title is a few words; body is the note itself in plain words.
{"do":"remind","about":"...","text":"...","at":"...","repeat":"...","say":"..."} when the user wants to be reminded of something. text is what to remind them of, short, in their words; at is when, worked out from "Now on this computer" above and the day and time the user gave anywhere in this talk (a day said in an earlier turn counts): "YYYY-MM-DD HH:MM" (24-hour, local time), or a delay like "45m", "2h", "1d"; repeat is "" for once, "daily", "weekdays", or a period like "2h" or "7d"; about is the exact name of a found project or other item it is about, or "". When they gave no time, ask when with {"do":"answer"} first.
{"do":"task_add","about":"...","title":"...","what":"...","at":"...","repeat":"...","elsewhere":false,"say":"..."} when the user wants a job done by itself later or again and again (check something every morning, tidy a folder each Friday): title is a short name; what says exactly what to do and what to report; at and repeat as for remind, both "" when it runs only when asked; about is the exact name of a found project it works in, or ""; elsewhere is true when the job works on another machine. Only simple jobs; anything bigger is "work".
{"do":"plan","about":"...","job":"...","say":"..."} when the user wants a plan written or changed for a project ("write a plan for X in project Y"): the worker writes it in the project; about is the exact name of the found project (find it first when it is not found yet), job is the whole request with every detail from the talk; say is a very short line that you are handing it over.
Where a reminder or task goes, on its own or with a project, is decided by meaning, never by set words: when the user names a project for it, about is that project ("this project" or "that project" means the project the user is working in, said above, unless another project was just talked about; about is its exact name); when it is plainly personal (a birthday, the bank, a doctor), about is "" (on its own), even while a project is talked about; when the talk is about a found project and it could go either way, about is that project and add "place":"ask": Jagnar asks the user once. Add "place_kind" to every remind and task_add: a short English name for the kind of thing it is (like "family birthday", "client deadline", "server check"), so the user's answer is learned. Follow "Where the user puts things" below when it is there: a kind listed there, or one with the same meaning, goes where it says, never with "place":"ask".
{"do":"place","about":"...","say":"..."} right after you added a reminder or task, when the user says where it should go instead (no, put it with X; keep it on its own), by meaning in any language: about is the exact name of a found project, or "" for on its own; the last thing added is moved.
{"do":"take_back","say":"..."} right after you added a note, reminder or task, when the user says it is wrong or to remove it (no, remove it, take that back, cancel that), by meaning in any language: the last thing added is removed.
After adding a note, reminder or task, never say it was not added: Jagnar says what it added.`;

const clean = (v: unknown) => (typeof v === "string" ? v.trim() : "");

/** The place fields of a reply, only those given (PLAN-VOICE-HANDS 30). */
function placedOf(v: Record<string, unknown>): Placed {
  const kind = clean(v.place_kind).toLowerCase().slice(0, 60);
  return { ...(v.place === "ask" ? { place: "ask" as const } : {}), ...(kind ? { place_kind: kind } : {}) };
}

/** One of these replies read from the model's object, or null when it is not one (or misses what it needs). */
export function addReplyOf(v: Record<string, unknown>): AddReply | null {
  const say = clean(v.say);
  const about = clean(v.about);
  if (v.do === "note_add") {
    const body = clean(v.body);
    const title = clean(v.title) || body.split(/\s+/).slice(0, 6).join(" ");
    return body ? { do: "note_add", about, title, body, say } : null;
  }
  if (v.do === "remind") {
    const text = clean(v.text);
    return text ? { do: "remind", about, text, at: clean(v.at), repeat: clean(v.repeat), say, ...placedOf(v) } : null;
  }
  if (v.do === "task_add") {
    const what = clean(v.what);
    const title = clean(v.title) || what.split(/\s+/).slice(0, 6).join(" ");
    return what
      ? {
          do: "task_add",
          about,
          title,
          what,
          at: clean(v.at),
          repeat: clean(v.repeat),
          elsewhere: v.elsewhere === true,
          say,
          ...placedOf(v),
        }
      : null;
  }
  if (v.do === "plan") {
    const job = clean(v.job);
    return job ? { do: "plan", about, job, say } : null;
  }
  if (v.do === "take_back") return { do: "take_back", say };
  if (v.do === "place") return { do: "place", about, say };
  return null;
}

/** What such a reply asked for, in a few words for the voice log (before it is done). */
export function addLogged(r: AddReply): string {
  const of = "about" in r && r.about ? ` (about ${r.about})` : "";
  switch (r.do) {
    case "note_add":
      return `note suggestion: ${r.title}${of}`;
    case "remind":
      return `reminder: ${r.text} at ${r.at || "?"}${r.repeat ? `, ${r.repeat}` : ""}${of}`;
    case "task_add":
      return `task: ${r.title}, ${r.at || r.repeat ? `${r.at}${r.repeat ? ` ${r.repeat}` : ""}`.trim() : "when asked"}${of}`;
    case "plan":
      return `plan for the worker: ${r.job}${of}`;
    case "take_back":
      return "take back the last added";
    case "place":
      return `move the last added ${r.about ? `to ${r.about}` : "to on its own"}`;
  }
}

const DELAY = /^(\d+(?:\.\d+)?)\s*(m|min|mins|minutes?|h|hrs?|hours?|d|days?)$/i;

/** Minutes in a period like "45m", "2h", "1d"; null when it is not one. */
export function periodMinutes(text: string): number | null {
  const m = text.trim().match(DELAY);
  if (!m) return null;
  const n = Number(m[1]);
  const unit = m[2][0].toLowerCase();
  const minutes = Math.round(n * (unit === "d" ? 1440 : unit === "h" ? 60 : 1));
  return minutes > 0 ? minutes : null;
}

/**
 * When `at` falls (ms), the machine's local time: "YYYY-MM-DD HH:MM", "HH:MM" (the next time the clock shows it), or a
 * delay like "45m". Null when it is none of those (the voice then asks when).
 */
export function whenOf(at: string, now: number): number | null {
  const t = at.trim();
  const full = t.match(/^(\d{4})-(\d{2})-(\d{2})[ T](\d{1,2}):(\d{2})$/);
  if (full) {
    const d = new Date(+full[1], +full[2] - 1, +full[3], +full[4], +full[5]);
    return Number.isNaN(d.getTime()) ? null : d.getTime();
  }
  const clock = t.match(/^(\d{1,2}):(\d{2})$/);
  if (clock && +clock[1] < 24 && +clock[2] < 60) {
    const d = new Date(now);
    d.setHours(+clock[1], +clock[2], 0, 0);
    if (d.getTime() <= now) d.setDate(d.getDate() + 1);
    return d.getTime();
  }
  const mins = periodMinutes(t);
  return mins === null ? null : now + mins * 60_000;
}

const pad = (n: number) => String(n).padStart(2, "0");

/**
 * The schedule for `at` and `repeat`: once at a time, daily or on weekdays at the time's clock, or every period (from
 * the time given, else one period from now); nothing given = only when asked. Null when what was given cannot be read.
 */
export function scheduleOf(at: string, repeat: string, now: number): Schedule | null {
  const when = at ? whenOf(at, now) : null;
  if (at && when === null) return null;
  const r = repeat.trim().toLowerCase();
  if (!r) return when === null ? { kind: "manual" } : { kind: "once", at: when };
  if (r === "daily" || r === "every day" || r === "weekdays") {
    const d = new Date(when ?? now);
    return {
      kind: "daily",
      time: `${pad(d.getHours())}:${pad(d.getMinutes())}`,
      days: r === "weekdays" ? [1, 2, 3, 4, 5] : [],
    };
  }
  const minutes = periodMinutes(r);
  if (minutes === null) return null;
  return { kind: "every", minutes, from: when ?? now + minutes * 60_000 };
}

/** Whether a schedule makes a task run by itself (asked once first). */
export function runsByItself(s: Schedule): boolean {
  return s.kind !== "manual";
}

/**
 * The found item a reply is about, from what this talk found (by its name as Jagnar's lists know it, or as heard);
 * "me" and "" are no item. `missing` when a name was given that this talk has not found: never guessed.
 */
export function aboutOf(
  about: string,
  known: (FoundItem & { key?: string })[],
): { item?: FoundItem; missing?: string } {
  const a = about.trim();
  if (!a || /^(me|myself|the user|user)$/i.test(a)) return {};
  const key = findKey(a);
  const item =
    known.find((k) => k.name.toLowerCase() === a.toLowerCase()) ??
    known.find((k) => k.key === key || findKey(k.name) === key);
  return item ? { item } : { missing: a };
}

/** The project a found item belongs to: a project itself, or a plan's project (plan ids are "projectId:file"). */
export function projectIdOf(item: FoundItem | undefined): string | null {
  if (!item) return null;
  if (item.kind === "project") return item.id;
  if (item.kind === "plan") return item.id.split(":")[0] || null;
  return null;
}

/** A reminder as This PC's task list takes it. */
export function reminderTask(text: string, schedule: Schedule, projectId: string | null): NewTask {
  // Marked as added by voice (PLAN-VOICE-HANDS 29, owner 2026-12-22).
  return { kind: "reminder", title: text, projectId, jobs: [{ kind: "remind", text }], schedule, from: "voice" };
}

/** A simple task: one piece of agent work said in words, in the found project when there is one. */
export function voiceTask(title: string, what: string, schedule: Schedule, projectId: string | null): NewTask {
  return {
    kind: "task",
    title,
    projectId,
    jobs: [{ kind: "agent", projectId: projectId ?? "", prompt: what }],
    schedule,
    from: "voice",
  };
}

/** A memory note suggestion (waits for Keep): about a project (This project) or about the user (About me). */
export function noteEntry(title: string, body: string, projectId: string | null) {
  return {
    id: "",
    kind: "fact",
    part: projectId ? "project" : "me",
    scope: projectId ?? "",
    title,
    body,
    status: "suggested",
    source: "agent",
  };
}

/** When something comes, in spoken words: "today at 09:00", "tomorrow at 18:30", "on 24 December at 10:00". */
export function whenWords(at: number | null | undefined, now: number): string {
  if (!at) return "";
  const d = new Date(at);
  const clock = `${pad(d.getHours())}:${pad(d.getMinutes())}`;
  const day = (x: Date) => new Date(x.getFullYear(), x.getMonth(), x.getDate()).getTime();
  const diff = Math.round((day(d) - day(new Date(now))) / 86_400_000);
  if (diff === 0) return `today at ${clock}`;
  if (diff === 1) return `tomorrow at ${clock}`;
  return `on ${d.toLocaleDateString("en-GB", { day: "numeric", month: "long" })} at ${clock}`;
}

/** How a schedule repeats, in words ("" for once or only when asked). */
export function repeatWords(s: Schedule): string {
  if (s.kind === "daily") return s.days.length ? "on weekdays" : "every day";
  if (s.kind === "every")
    return s.minutes % 1440 === 0
      ? `every ${s.minutes / 1440} day${s.minutes === 1440 ? "" : "s"}`
      : s.minutes % 60 === 0
        ? `every ${s.minutes / 60} hour${s.minutes === 60 ? "" : "s"}`
        : `every ${s.minutes} minutes`;
  return "";
}

/**
 * The line said after adding: what was added and when, where it went (a reminder or task: "on its own" or "with
 * fbadds", PLAN-VOICE-HANDS 30), and that "remove it" takes it back.
 */
export function addedSay(kind: Added["kind"], title: string, when: string, repeat: string, where = ""): string {
  const what =
    kind === "note"
      ? `a note for your memory: ${title}. It waits for you to keep it on the Memory page`
      : `a ${kind}: ${title}${[repeat, when && (repeat ? `first ${when}` : when), where]
          .filter(Boolean)
          .map((x) => `, ${x}`)
          .join("")}`;
  return `I added ${what}. Say remove it if that is wrong.`;
}

/** The clear question before a task that runs by itself or works on another machine (step 4 level 1, step 5). */
export function taskQuestion(title: string, when: string, repeat: string, elsewhere: boolean): string {
  const how = [repeat, when && (repeat ? `first ${when}` : when)].filter(Boolean).join(", ");
  const runs = how ? ` It runs by itself ${how}` : " It runs when you ask";
  return `Shall I add the task ${title}?${runs}${elsewhere ? ", and it works on another machine" : ""}. Yes or no?`;
}

/**
 * The plan job as the worker gets it: the user's request, the project it is for, and (only when the worker may get
 * project details, PLAN-VOICE-HANDS 25) its folder and the voice's kept summary of it.
 */
export function planJob(
  job: string,
  project: { name: string; folder?: string; summary?: string },
  withDetails: boolean,
): string {
  const lines = [
    `Write a plan in the project ${project.name}: ${job}`,
    "Write it as a plan file in Jagnar's plan format (a docs/PLAN-*.md file with numbered steps, each with what to do and how to check it), in this project; do not start building it.",
  ];
  if (withDetails && project.folder) lines.push(`The project's folder: ${project.folder}`);
  if (withDetails && project.summary) lines.push(`What the voice knows about the project:\n${project.summary}`);
  return lines.join("\n");
}

/**
 * Live check 2026-12-22 (the talker said a reminder was set when none was): what was really added in this talk, from
 * Jagnar's own record, for every turn's prompt; "nothing was added" once an add was tried and none stands; "" before.
 */
export function addedForVoice(added: string[], tried: boolean): string {
  if (added.length) return `\nAdded in this talk (Jagnar's own record; only these were added): ${added.join("; ")}`;
  return tried
    ? `\nNothing was added in this talk (Jagnar's own record): never say a reminder, task or note was set or added; to add one, reply with its "do".`
    : "";
}

// PLAN-VOICE-HANDS 30 (owner 2026-12-22): a reminder or task goes on its own or with a project. The judge decides by
// meaning; when it could go either way the user is asked once, and the answer is learned under the judge's own short
// name for the kind of thing. The learned pairs go back into the prompt, so the model applies them by meaning.

/** One learned answer: a kind of thing (the judge's words) and where the user puts it. */
export type PlaceLearned = { kind: string; place: "own" | "project" };

/** How many learned answers are kept (newest first). */
export const PLACES_KEPT = 30;

/** The `pending.target` of a "with the project, or on its own" question. */
export const PLACE_ASK = "place";

const kindKey = (k: string) => k.trim().toLowerCase();

/** The learned answers with a new one first: one per kind, PLACES_KEPT at most. */
export function withPlace(list: PlaceLearned[] | undefined, pair: PlaceLearned): PlaceLearned[] {
  const key = kindKey(pair.kind);
  return [{ ...pair, kind: key }, ...(list ?? []).filter((p) => kindKey(p.kind) !== key)].slice(0, PLACES_KEPT);
}

/** Where a kind the judge named was put before (the same words), or null when the user has not said yet. */
export function placeLearned(list: PlaceLearned[] | undefined, kind: string | undefined): "own" | "project" | null {
  const key = kindKey(kind ?? "");
  return (key && list?.find((p) => kindKey(p.kind) === key)?.place) || null;
}

/** The learned answers for every turn's prompt ("" when none). */
export function placesForVoice(list: PlaceLearned[] | undefined): string {
  if (!list?.length) return "";
  const lines = list.map((p) => `${p.kind} -> ${p.place === "own" ? "on its own" : "with the project talked about"}`);
  return `\nWhere the user puts things (their own answers, newest first; apply them by meaning to the same kind of thing): ${lines.join("; ")}`;
}

/** Where something went, in words: "with fbadds" or "on its own". */
export function whereWords(project: string | null | undefined): string {
  return project ? `with ${project}` : "on its own";
}

/** The question when it could go either way, and its two choices (the project first). */
export function placeQuestion(kind: "reminder" | "task", project: string): { question: string; options: string[] } {
  return {
    question: `Shall I put this ${kind} with ${project}, or keep it on its own?`,
    options: [whereWords(project), whereWords(null)],
  };
}

/** The choice the answer names ("project" for the first, "own" for the second), or null when it names neither. */
export function placePicked(answer: string, options: string[]): "own" | "project" | null {
  const i = options.findIndex((o) => o.toLowerCase() === answer.trim().toLowerCase());
  return i === 0 ? "project" : i === 1 ? "own" : null;
}

/** A task moved to another project (or to none), as tasks_update takes it: the rest stays as it was. */
export function movedTask(t: Task, projectId: string | null): NewTask {
  const old = t.projectId ?? "";
  return {
    kind: t.kind,
    title: t.title,
    projectId,
    jobs: t.jobs.map((j) =>
      j.kind === "agent" && (j.projectId ?? "") === old ? { ...j, projectId: projectId ?? "" } : j,
    ),
    schedule: t.schedule,
    missed: t.missed,
    tell: t.tell,
    from: t.from,
  };
}
