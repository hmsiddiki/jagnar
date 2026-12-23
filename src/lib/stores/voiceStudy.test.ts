import { afterEach, beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { callThisPc } = await import("$lib/remote");
const { voice } = await import("./voice.svelte");
const { STUDY_MAX, STUDY_MOMENTS, restudyPrompt, studyChain, studyLogLine, studyOf, studyPrompt } =
  await import("$lib/voiceStudy");
import type { FoundItem } from "$lib/voiceFind";
import type { Study } from "$lib/voiceStudy";

const jagnar: FoundItem = { kind: "project", id: "p1", name: "Jagnar", detail: "~/p/jagnar" };
const KEPT = "Jagnar is the user's editor; the voice plan is at step 24.";

const study = (over: Partial<Study> = {}): Study => ({
  state: "same",
  name: "Jagnar",
  summary: KEPT,
  material: "",
  changed: [],
  gone: [],
  built: false,
  sources: [],
  made_at: 1,
  ...over,
});

/**
 * A fake This PC: the talker's replies in turn, the quiet summary model's reply, a lookup that finds `item`, the study
 * the core answers (or a promise of it), and every call kept.
 */
function pc(replies: string[], st: Study | Promise<Study> | null, item: FoundItem = jagnar, summary = "New summary.") {
  const turns: string[] = [];
  const quiet: string[] = [];
  const saved: Record<string, unknown>[] = [];
  const spoken: string[] = [];
  const log: { heard: string; route: string; said: string }[] = [];
  const studies: string[] = [];
  vi.mocked(callThisPc).mockImplementation((async (cmd: string, args: Record<string, unknown>) => {
    if (cmd === "voice_answer") {
      if (args.quiet === true) {
        quiet.push(String(args.prompt ?? ""));
        return { raw: summary, spoken: false };
      }
      turns.push(String(args.prompt ?? ""));
      return { raw: replies.shift() ?? "", spoken: false, firstWordsMs: 1, totalMs: 1 };
    }
    if (cmd === "voice_find")
      return { result: "found", items: [item], key: String(args.name).toLowerCase(), learned: false, gone: false };
    if (cmd === "voice_study") {
      studies.push(String(args.id));
      return st;
    }
    if (cmd === "voice_study_save") {
      saved.push(args);
      return { summary: args.summary };
    }
    if (cmd === "voice_speak") {
      spoken.push(String(args.text));
      return null;
    }
    if (cmd === "voice_log_add") {
      log.push(args.turn as never);
      return null;
    }
    return cmd === "voice_see" ? { windows: [] } : [];
  }) as never);
  return { turns, quiet, saved, spoken, log, studies };
}

const FIND = '{"do":"find","name":"jagnar","kind":"project","say":"Give me a moment."}';
const ANSWER = '{"do":"answer","say":"Here is where Jagnar stands."}';

beforeEach(() => {
  voice.unsaid = "";
  voice.history = [];
  voice.pending = null;
  voice.endFinds();
  // One model talks and decides here (PLAN-VOICE-HANDS 39: the paid talker's reviewer is switched off).
  voice.status = { running: false, settings: { claude_review_model: "off", decide_here: false } } as never;
  voice.have = { nvidiaKey: false, claude: true, models: [] } as never;
});

afterEach(() => {
  vi.useRealTimers();
});

describe("a found project is studied, its summary kept and checked against stamps (PLAN-VOICE-HANDS 24)", () => {
  it("unchanged: the kept summary answers at once, with no model call and no saving", async () => {
    const f = pc([FIND, ANSWER], study());
    expect(await voice.respond("what about jagnar", "")).toMatchObject({ say: "Here is where Jagnar stands." });
    expect(f.studies).toEqual(["p1"]);
    expect(f.quiet).toEqual([]);
    expect(f.saved).toEqual([]);
    expect(f.spoken).not.toContain(STUDY_MOMENTS);
    expect(f.turns[1]).toContain(`Found just now in Jagnar's lists for these words`);
    expect(f.turns[1]).toContain(KEPT);
    expect(f.log.find((l) => l.route === "study")?.said).toBe("Jagnar: used kept summary (unchanged)");
    // Known for the rest of the talk with its summary: not looked up or studied again.
    f.turns.length = 0;
    vi.mocked(callThisPc).mockClear();
    const g = pc([FIND, ANSWER], study());
    await voice.respond("and jagnar again", "");
    expect(g.studies).toEqual([]);
    expect(g.turns.at(-1)).toContain(KEPT);
  });

  it("changed: only the changed material and the old summary go to the model; kept with fresh stamps", async () => {
    const sources = [{ kind: "file", id: "src/a.rs", name: "src/a.rs", stamp: "20:2" }];
    const f = pc(
      [FIND, ANSWER],
      study({
        state: "changed",
        material: "Changed since the summary:\n- src/a.rs: fn gamma:2",
        changed: ["file src/a.rs"],
        sources,
      }),
    );
    await voice.respond("what about jagnar", "");
    expect(f.quiet).toHaveLength(1);
    expect(f.quiet[0]).toBe(
      restudyPrompt({ name: "Jagnar", summary: KEPT, material: "Changed since the summary:\n- src/a.rs: fn gamma:2" }),
    );
    expect(f.saved).toEqual([{ id: "p1", summary: "New summary.", sources }]);
    expect(f.turns[1]).toContain("New summary.");
    expect(f.turns[1]).not.toContain(KEPT);
    expect(f.log.find((l) => l.route === "study")?.said).toBe("Jagnar: re-studied 1 changed source: file src/a.rs");
  });

  it("a project without an index: built, said to take a few more moments, studied fresh", async () => {
    const f = pc(
      [FIND, ANSWER],
      study({ state: "new", summary: "", built: true, material: "Folder ~/p/jagnar: 3 files", made_at: 0 }),
    );
    await voice.respond("what about jagnar", "");
    expect(f.spoken).toContain(STUDY_MOMENTS);
    expect(f.quiet[0]).toBe(studyPrompt({ name: "Jagnar", material: "Folder ~/p/jagnar: 3 files" }));
    expect(f.log.find((l) => l.route === "study")?.said).toBe("Jagnar: index built; studied fresh");
  });

  it("a slow study says it takes a few more moments, then the answer comes", async () => {
    vi.useFakeTimers();
    let done: (s: Study) => void = () => {};
    const f = pc([FIND, ANSWER], new Promise<Study>((r) => (done = r)));
    const reply = voice.respond("what about jagnar", "");
    await vi.advanceTimersByTimeAsync(3100);
    expect(f.spoken).toContain(STUDY_MOMENTS);
    done(study());
    expect(await reply).toMatchObject({ say: "Here is where Jagnar stands." });
    expect(f.spoken.filter((s) => s === STUDY_MOMENTS)).toHaveLength(1);
  });

  it("every model failing keeps the old summary and saves nothing; other kinds are not studied", async () => {
    const f = pc([FIND, ANSWER], study({ state: "changed", material: "x", changed: ["note A"] }), jagnar, "");
    await voice.respond("what about jagnar", "");
    expect(f.saved).toEqual([]);
    expect(f.turns[1]).toContain(KEPT);
    expect(f.log.find((l) => l.route === "study")?.said).toContain("not studied");
    voice.endFinds();
    const task: FoundItem = { kind: "task", id: "t1", name: "Check disks", detail: "daily" };
    const g = pc(['{"do":"find","name":"check disks","kind":"task"}', ANSWER], study(), task);
    await voice.respond("about check disks", "");
    expect(g.studies).toEqual([]);
  });

  it("a project the voice opened is studied quietly at once, so a question about it gets its summary", async () => {
    const f = pc([ANSWER], study({ state: "new", summary: "", built: true, material: "Folder ~/p/fb: 3 files" }));
    voice.knowOpened("p1", "Jagnar");
    await vi.waitFor(() => expect(voice.known[0]?.summary).toBe("New summary."));
    expect(f.studies).toEqual(["p1"]);
    // Started by itself: nothing said while it works, even when an index was built.
    expect(f.spoken).not.toContain(STUDY_MOMENTS);
    await voice.respond("tell me about that project", "");
    expect(f.turns.at(-1)).toContain("New summary.");
  });

  it("a project known by name only is studied when the talk looks it up; the talker is told not to guess", async () => {
    const f = pc([FIND, ANSWER], study());
    voice.known = [{ kind: "project", id: "p1", name: "Jagnar", key: "jagnar" }];
    await voice.respond("what about jagnar", "");
    expect(f.studies).toEqual(["p1"]);
    expect(f.turns.at(-1)).toContain(KEPT);
    const { knownForVoice } = await import("$lib/voiceFind");
    expect(knownForVoice([{ kind: "project", id: "p2", name: "Shop" }], "")).toContain("never describe it or guess");
  });

  it("a core answer of another shape is no study; the log lines and caps", () => {
    expect(studyOf([])).toBeNull();
    expect(studyOf({ state: "odd" })).toBeNull();
    expect(studyOf({ state: "same", summary: "S" })).toMatchObject({ state: "same", summary: "S", built: false });
    expect(studyLogLine(study({ state: "changed", changed: ["file a"], gone: ["note b"] }), true)).toBe(
      "re-studied 2 changed sources: file a, note b (gone)",
    );
    expect(STUDY_MAX).toBe(900);
    const all = { gemini: true, cloudflare: true, free: true, local: true, nemotron: true, claude: true };
    expect(studyChain(all).at(-1)).toBe("claude");
  });
});
