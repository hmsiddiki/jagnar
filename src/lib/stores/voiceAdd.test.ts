import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { callThisPc } = await import("$lib/remote");
const { voice, VOICE_SYSTEM, parseReply, loggedSaid } = await import("./voice.svelte");
import { reminderTask, scheduleOf, voiceTask, whenOf, type AddReply } from "$lib/voiceAdd";
import type { NewTask, Task } from "./tasks.svelte";

// PLAN-VOICE-HANDS 26: the voice adds a note suggestion, a reminder or a task about what it found, takes the last back,
// and hands a plan to the worker with the found project.

/** 2026-12-22 15:00 local time. */
const NOW = new Date(2026, 11, 22, 15, 0).getTime();

const jagnar = {
  kind: "project" as const,
  id: "p1",
  name: "Jagnar",
  detail: "/p/jagnar. A voice-first editor.",
  folder: "/p/jagnar",
  summary: "A voice-first editor.",
  key: "jagnar",
};

/** A fake This PC: its memory entries and task list (as the Memory and Tasks pages keep them), and the voice log. */
function pc() {
  const memory: Record<string, unknown>[] = [];
  const tasks: Task[] = [];
  const log: { heard: string; route: string; said: string }[] = [];
  let n = 0;
  vi.mocked(callThisPc).mockImplementation((async (cmd: string, args: Record<string, unknown>) => {
    if (cmd === "memory_save") {
      const e = { ...(args.entry as object), id: `m${++n}` } as Record<string, unknown>;
      memory.push(e);
      return e;
    }
    if (cmd === "memory_delete") {
      memory.splice(
        memory.findIndex((e) => e.id === args.id),
        1,
      );
      return null;
    }
    if (cmd === "tasks_add") {
      const t = args.task as NewTask;
      const s = t.schedule;
      const task = {
        ...t,
        id: `t${++n}`,
        title: t.title ?? "",
        projectId: t.projectId ?? null,
        nextAt: s.kind === "once" ? s.at : s.kind === "every" ? s.from : null,
        state: "on",
      } as Task;
      tasks.push(task);
      return task;
    }
    if (cmd === "tasks_remove") {
      const i = tasks.findIndex((t) => t.id === args.id);
      if (i >= 0) tasks.splice(i, 1);
      return i >= 0;
    }
    if (cmd === "voice_log_add") {
      log.push(args.turn as never);
      return null;
    }
    return null;
  }) as never);
  return { memory, tasks, log };
}

beforeEach(() => {
  voice.history = [];
  voice.pending = null;
  voice.endFinds();
  voice.status = null;
  voice.known = [jagnar];
});

describe("the voice's adding replies (PLAN-VOICE-HANDS 26)", () => {
  it("the model is told about them, and they are read", () => {
    for (const d of ['"do":"note_add"', '"do":"remind"', '"do":"task_add"', '"do":"plan"', '"do":"take_back"'])
      expect(VOICE_SYSTEM).toContain(d);
    expect(
      parseReply('{"do":"remind","about":"Jagnar","text":"test reminder","at":"2026-12-23 09:00","say":"OK"}'),
    ).toEqual({ do: "remind", about: "Jagnar", text: "test reminder", at: "2026-12-23 09:00", repeat: "", say: "OK" });
    expect(parseReply('{"do":"note_add","about":"me","body":"Likes short answers"}')).toMatchObject({
      do: "note_add",
      title: "Likes short answers",
    });
    expect(
      parseReply(
        '{"do":"task_add","title":"check","what":"check the test site","repeat":"daily","at":"08:00","elsewhere":true}',
      ),
    ).toMatchObject({
      do: "task_add",
      elsewhere: true,
    });
    expect(parseReply('{"do":"plan","about":"Jagnar","job":"a plan for search"}')).toMatchObject({ do: "plan" });
    expect(parseReply('{"do":"take_back"}')).toEqual({ do: "take_back", say: "" });
    // Missing what it needs: not an action (its words, if any, are an answer).
    expect(parseReply('{"do":"remind","say":"When?"}')).toEqual({ do: "answer", say: "When?" });
    expect(loggedSaid(parseReply('{"do":"remind","text":"call","at":"10:00","about":"Jagnar"}'))).toBe(
      "reminder: call at 10:00 (about Jagnar)",
    );
  });

  it("spoken times: a date and time, a clock time (next time it shows), a delay, repeats", () => {
    expect(whenOf("2026-12-23 09:00", NOW)).toBe(new Date(2026, 11, 23, 9, 0).getTime());
    expect(whenOf("16:30", NOW)).toBe(new Date(2026, 11, 22, 16, 30).getTime());
    expect(whenOf("09:00", NOW)).toBe(new Date(2026, 11, 23, 9, 0).getTime());
    expect(whenOf("45m", NOW)).toBe(NOW + 45 * 60_000);
    expect(whenOf("soon", NOW)).toBeNull();
    expect(scheduleOf("", "", NOW)).toEqual({ kind: "manual" });
    expect(scheduleOf("08:00", "weekdays", NOW)).toEqual({ kind: "daily", time: "08:00", days: [1, 2, 3, 4, 5] });
    expect(scheduleOf("", "2h", NOW)).toEqual({ kind: "every", minutes: 120, from: NOW + 120 * 60_000 });
    expect(scheduleOf("whenever", "", NOW)).toBeNull();
  });

  it("a note about a found project is a suggestion waiting for Keep, in This project", async () => {
    const f = pc();
    voice.history = [{ user: "remember that", said: "" }];
    const r = parseReply('{"do":"note_add","about":"Jagnar","title":"Search","body":"Search stays keyless."}');
    const a = await voice.add(r as Exclude<AddReply, { do: "plan" }>, "remember that", NOW);
    expect(f.memory).toEqual([
      expect.objectContaining({ part: "project", scope: "p1", status: "suggested", source: "agent", title: "Search" }),
    ]);
    expect(a.say).toContain("waits for you to keep it");
    expect(voice.lastAdded).toEqual({ kind: "note", id: "m1", title: "Search" });
    expect(f.log.at(-1)).toMatchObject({ route: "note_add" });
    expect(f.log.at(-1)?.said).toContain("(id m1)");
    expect(voice.history.at(-1)?.said).toBe(a.say);
  });

  it("a note about the user goes to About me, still waiting for Keep", async () => {
    const f = pc();
    await voice.add({ do: "note_add", about: "me", title: "Mornings", body: "Works early.", say: "" }, "", NOW);
    expect(f.memory[0]).toMatchObject({ part: "me", scope: "", status: "suggested" });
  });

  it("a reminder about a found project shows in the list with the right time and kind, said back; no yes asked", async () => {
    const f = pc();
    const a = await voice.add(
      { do: "remind", about: "Jagnar", text: "test reminder", at: "2026-12-23 09:00", repeat: "", say: "" },
      "remind me",
      NOW,
    );
    expect(f.tasks).toEqual([
      expect.objectContaining({
        kind: "reminder",
        title: "test reminder",
        projectId: "p1",
        jobs: [{ kind: "remind", text: "test reminder" }],
        schedule: { kind: "once", at: new Date(2026, 11, 23, 9, 0).getTime() },
      }),
    ]);
    expect(a).toEqual({
      say: "I added a reminder: test reminder, tomorrow at 09:00. Say remove it if that is wrong.",
      listen: false,
    });
    expect(voice.pending).toBeNull();
    expect(f.log.at(-1)).toMatchObject({ route: "remind" });
    expect(f.log.at(-1)?.said).toMatch(
      /added reminder "test reminder" \(id t\d\), tomorrow at 09:00, about project Jagnar/,
    );
  });

  it("a reminder with no time readable asks when, adding nothing", async () => {
    const f = pc();
    const a = await voice.add({ do: "remind", about: "", text: "call", at: "later", repeat: "", say: "" }, "", NOW);
    expect(f.tasks).toEqual([]);
    expect(a).toEqual({ say: "When shall I remind you about call?", listen: true });
  });

  it("a task run only when asked is added at once; one on a schedule asks once and is added on the yes", async () => {
    const f = pc();
    await voice.add(
      {
        do: "task_add",
        about: "Jagnar",
        title: "tidy",
        what: "tidy the test folder",
        at: "",
        repeat: "",
        elsewhere: false,
        say: "",
      },
      "",
      NOW,
    );
    expect(f.tasks[0]).toMatchObject({
      kind: "task",
      projectId: "p1",
      schedule: { kind: "manual" },
      jobs: [{ kind: "agent", projectId: "p1", prompt: "tidy the test folder" }],
    });
    const a = await voice.add(
      {
        do: "task_add",
        about: "",
        title: "site check",
        what: "check the test site",
        at: "08:00",
        repeat: "daily",
        elsewhere: false,
        say: "",
      },
      "",
      NOW,
    );
    expect(f.tasks.length).toBe(1);
    expect(a.listen).toBe(true);
    expect(a.say).toMatch(/^Shall I add the task site check\? It runs by itself every day/);
    expect(voice.pending).toMatchObject({ act: "add", question: a.say });
    expect(await voice.addAnswer(true, "yes", NOW + 5_000)).toContain("I added a task: site check, every day");
    expect(f.tasks[1]).toMatchObject({
      kind: "task",
      projectId: null,
      schedule: { kind: "daily", time: "08:00", days: [] },
    });
  });

  it("the scheduled task's question: a no or a late yes adds nothing; another machine asks too", async () => {
    const f = pc();
    const task = {
      do: "task_add" as const,
      about: "",
      title: "x",
      what: "do x",
      at: "",
      repeat: "1d",
      elsewhere: false,
      say: "",
    };
    await voice.add(task, "", NOW);
    expect(await voice.addAnswer(false, "no", NOW + 1000)).toBe("OK, I did not add it.");
    await voice.add(task, "", NOW);
    expect(await voice.addAnswer(true, "yes", NOW + 31_000)).toContain("timed out");
    expect(f.tasks).toEqual([]);
    const a = await voice.add({ ...task, repeat: "", elsewhere: true }, "", NOW);
    expect(a.say).toContain("another machine");
    expect(f.tasks).toEqual([]);
  });

  it("no, remove it: the last added is taken back, once", async () => {
    const f = pc();
    await voice.add({ do: "remind", about: "", text: "test reminder", at: "45m", repeat: "", say: "" }, "", NOW);
    expect(f.tasks.length).toBe(1);
    const a = await voice.add({ do: "take_back", say: "" }, "no, remove it", NOW);
    expect(f.tasks).toEqual([]);
    expect(a.say).toBe("OK, I removed the reminder test reminder.");
    expect(f.log.at(-1)).toMatchObject({ route: "take_back" });
    expect(f.log.at(-1)?.said).toMatch(/removed reminder "test reminder" \(id t\d\)/);
    expect((await voice.add({ do: "take_back", say: "" }, "", NOW)).say).toContain("nothing I added");
    await voice.add({ do: "note_add", about: "me", title: "n", body: "test note", say: "" }, "", NOW);
    await voice.add({ do: "take_back", say: "" }, "", NOW);
    expect(f.memory).toEqual([]);
  });

  it("a name this talk has not found is never guessed: nothing is added", async () => {
    const f = pc();
    const a = await voice.add({ do: "note_add", about: "Dirova", title: "t", body: "b", say: "" }, "", NOW);
    expect(a.say).toContain("I have not found Dirova");
    expect(f.memory).toEqual([]);
  });

  it("the talk ending forgets what was added (nothing to take back next talk)", async () => {
    pc();
    await voice.add({ do: "remind", about: "", text: "r", at: "1h", repeat: "", say: "" }, "", NOW);
    voice.endFinds();
    expect(voice.lastAdded).toBeNull();
  });
});

describe("live check 2026-12-22: the reminder said to be set was never added", () => {
  it("a reminder about a name not found in this talk is still added, not linked to anything", async () => {
    const f = pc();
    const a = await voice.add(
      { do: "remind", about: "fbadds", text: "test anniversary", at: "2026-12-25 18:00", repeat: "", say: "" },
      "at six pm",
      NOW,
    );
    expect(f.tasks).toHaveLength(1);
    expect(f.tasks[0]).toMatchObject({ kind: "reminder", title: "test anniversary", projectId: null });
    expect(a.say).toContain("test anniversary");
    expect(f.log.at(-1)?.said).toContain('"fbadds" not found in this talk: not linked');
  });

  it("a project the voice opened in this talk counts as found: a note about it is linked to it", async () => {
    const f = pc();
    voice.known = [];
    voice.knowOpened("p7", "fbadds");
    await voice.add({ do: "note_add", about: "fbadds", title: "t", body: "test note", say: "" }, "", NOW);
    expect(f.memory).toHaveLength(1);
    expect(f.memory[0]).toMatchObject({ part: "project", scope: "p7" });
    // Opened only by name: no folder or summary goes to the talker with it.
    expect(voice.known[0]).toEqual({ kind: "project", id: "p7", name: "fbadds", key: "fbadds" });
  });

  it("every turn is told what was really added in this talk, or that nothing was", async () => {
    pc();
    expect(voice.addedLine()).toBe("");
    await voice.add({ do: "note_add", about: "Dirova", title: "t", body: "b", say: "" }, "", NOW);
    expect(voice.addedLine()).toContain("Nothing was added in this talk");
    await voice.add(
      { do: "remind", about: "", text: "test call", at: "2026-12-25 18:00", repeat: "", say: "" },
      "",
      NOW,
    );
    expect(voice.addedLine()).toContain('reminder "test call"');
    expect(voice.addedLine()).not.toContain("Nothing was added");
    await voice.add({ do: "take_back", say: "" }, "", NOW);
    expect(voice.addedLine()).toContain("Nothing was added in this talk");
    voice.endFinds();
    expect(voice.addedLine()).toBe("");
  });

  it("the adding rules tell the model to take the day from the whole talk", () => {
    expect(VOICE_SYSTEM).toContain("a day said in an earlier turn counts");
  });
});

describe("a plan request goes to the worker with the found project (PLAN-VOICE-HANDS 26)", () => {
  const plan = { do: "plan" as const, about: "Jagnar", job: "a plan for offline search", say: "" };
  const paid = { kind: "paid" as const, agentId: "claude-code", name: "Claude Code" };
  const free = { kind: "free" as const, agentId: "jagnar", name: "the free models" };

  it("the paid worker gets the project's folder and summary, in that project", () => {
    const f = pc();
    const h = voice.planHandOff(plan, { id: "p9", name: "Open" }, paid);
    if ("say" in h) throw new Error(h.say);
    expect(h.projectId).toBe("p1");
    expect(h.brief).toContain("Write a plan in the project Jagnar: a plan for offline search");
    expect(h.brief).toContain("plan format");
    expect(h.brief).toContain("/p/jagnar");
    expect(h.brief).toContain("A voice-first editor.");
    expect(f.log.at(-1)).toMatchObject({ route: "plan" });
    expect(f.log.at(-1)?.said).toContain("with its folder and summary");
  });

  it("a worker not allowed project details never starts in the project: an allowed worker takes it, or it is said", () => {
    const f = pc();
    const both = { paid: { id: "claude-code", name: "Claude Code" }, paidLimited: false, free: true };
    // The free models are not allowed by default: the paid agent (allowed) takes the plan, with the details.
    const h = voice.planHandOff(plan, null, free, both);
    if ("say" in h) throw new Error(h.say);
    expect(h.seat).toEqual(paid);
    expect(h.projectId).toBe("p1");
    expect(h.brief).toContain("A voice-first editor.");
    // No allowed worker (no paid agent, or it is at its limit): nothing starts in the project folder, it is said.
    const none = voice.planHandOff(plan, null, free, { paidLimited: false, free: true });
    expect(none).toMatchObject({ say: expect.stringContaining("not allowed project details") });
    expect(voice.planHandOff(plan, null, free, { ...both, paidLimited: true })).toMatchObject({
      say: expect.stringContaining("not allowed project details"),
    });
    expect(f.log.at(-1)?.said ?? "").not.toContain("sent to the free models");
    // Allowed in Settings, Voice: the free models get it, with the details.
    voice.status = { running: true, settings: { on: true, project_models: ["claude", "free"] } } as never;
    const g = voice.planHandOff(plan, null, free, both);
    expect("seat" in g && g.seat).toEqual(free);
    expect("brief" in g && g.brief).toContain("A voice-first editor.");
  });

  it("no project found or open, or no worker: said, nothing handed over", () => {
    pc();
    voice.known = [];
    expect(voice.planHandOff({ ...plan, about: "" }, null, paid)).toEqual({
      say: "Which project is the plan for? Name it and I will look it up.",
    });
    expect(voice.planHandOff(plan, null, paid)).toMatchObject({ say: expect.stringContaining("not found Jagnar") });
    const open = voice.planHandOff({ ...plan, about: "" }, { id: "p9", name: "Open" }, paid);
    expect("projectId" in open && open.projectId).toBe("p9");
    expect(voice.planHandOff({ ...plan, about: "" }, { id: "p9", name: "Open" }, { none: "No worker." })).toEqual({
      say: "I cannot hand this over: No worker.",
    });
  });
});

// PLAN-VOICE-HANDS 29: what the voice adds is marked, so the Organiser shows "by voice".
describe("the voice's adds", () => {
  it("are marked as from the voice", () => {
    expect(reminderTask("test reminder", { kind: "manual" }, null).from).toBe("voice");
    expect(voiceTask("test task", "check the test page", { kind: "manual" }, "p1")).toMatchObject({
      from: "voice",
      projectId: "p1",
    });
  });
});
