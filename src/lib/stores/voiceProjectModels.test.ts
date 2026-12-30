import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { callThisPc } = await import("$lib/remote");
const { voice } = await import("./voice.svelte");
const {
  PROJECT_MODELS_DEFAULT,
  PROJECT_NONE_SAY,
  STUDY_NONE_SAY,
  carriesProject,
  projectModelsOf,
  projectOrder,
  projectSay,
  studyChain,
  withoutProjectDetail,
} = await import("$lib/voiceStudy");
import type { Talker } from "./voice.svelte";
import type { FoundItem } from "$lib/voiceFind";
import type { Study } from "$lib/voiceStudy";

const FOLDER = "~/p/jagnar";
const jagnar: FoundItem = { kind: "project", id: "p1", name: "Jagnar", detail: FOLDER };
const KEPT = "Jagnar is the user's editor; the voice plan is at step 25.";
const FIND = '{"do":"find","name":"jagnar","kind":"project","say":"Give me a moment."}';
const ANSWER = '{"do":"answer","say":"Here is where Jagnar stands."}';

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

/** Which model a voice_answer call went to. */
function whoOf(args: Record<string, unknown>): Talker {
  const setup = String(args.setup ?? "");
  if (setup.includes("cloudflare/")) return "cloudflare";
  if (setup.includes("gemini/")) return "gemini";
  return args.via === "local" ? "local" : "claude";
}

/**
 * A fake This PC where Cloudflare free talks and Gemini judges: each model answers `reply` (a find first, then an
 * answer), every turn's prompt is kept by who got it, and quiet (summary) calls, saves, speech and log lines too.
 */
function pc(st: Study) {
  const turns: { who: Talker; prompt: string }[] = [];
  const quiet: Talker[] = [];
  const saved: unknown[] = [];
  const spoken: string[] = [];
  const log: { route: string; said: string; fell?: string }[] = [];
  const studies: string[] = [];
  vi.mocked(callThisPc).mockImplementation((async (cmd: string, args: Record<string, unknown>) => {
    if (cmd === "voice_answer") {
      const who = whoOf(args);
      if (args.quiet === true) {
        quiet.push(who);
        return { raw: "New summary.", spoken: false };
      }
      const prompt = String(args.prompt ?? "");
      turns.push({ who, prompt });
      // Before anything is found the model looks it up; with it found it answers.
      const raw = prompt.includes("Found just now") || prompt.includes("Known in this talk") ? ANSWER : FIND;
      return { raw, spoken: false, firstWordsMs: 1, totalMs: 1 };
    }
    if (cmd === "voice_find")
      return { result: "found", items: [jagnar], key: String(args.name).toLowerCase(), learned: false, gone: false };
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
    if (cmd === "voice_set") return { settings: { ...voice.status?.settings, ...(args.values as object) } };
    return cmd === "voice_see" ? { windows: [] } : [];
  }) as never);
  return { turns, quiet, saved, spoken, log, studies };
}

function settings(project_models?: Talker[]) {
  voice.status = { running: true, settings: project_models ? { project_models } : {} } as never;
}

beforeEach(() => {
  voice.unsaid = "";
  voice.history = [];
  voice.pending = null;
  voice.endFinds();
  settings();
  // Cloudflare free talks, Gemini judges.
  voice.have = {
    cloudflareUrl: "https://api.cloudflare.com/client/v4/accounts/acc1/ai/v1",
    geminiKey: true,
    claude: true,
    models: [],
  } as never;
});

describe("which models may get project details (PLAN-VOICE-HANDS 25)", () => {
  it("a project turn with a talker not allowed goes to Gemini, said once a talk; the talker never sees the details", async () => {
    settings(["claude", "local", "gemini"]);
    const f = pc(study());
    expect(await voice.respond("what about jagnar", "")).toMatchObject({ say: "Here is where Jagnar stands." });
    const withDetail = f.turns.filter((t) => t.prompt.includes(KEPT));
    expect(withDetail.length).toBeGreaterThan(0);
    expect(withDetail.every((t) => t.who === "gemini")).toBe(true);
    expect(f.turns.filter((t) => t.who === "cloudflare").some((t) => t.prompt.includes(FOLDER))).toBe(false);
    expect(f.spoken.filter((s) => s === projectSay("gemini"))).toHaveLength(1);
    expect(f.log.some((l) => (l.fell ?? "").includes("Cloudflare free not allowed"))).toBe(true);
    // The next turn of the same talk still carries the details ("Known in this talk"): Gemini again, not said again.
    await voice.respond("and what is next there", "");
    expect(f.turns.at(-1)?.who).toBe("gemini");
    expect(f.turns.at(-1)?.prompt).toContain(KEPT);
    expect(f.spoken.filter((s) => s === projectSay("gemini"))).toHaveLength(1);
  });

  it("allowing the talker changes who gets it: Cloudflare talks with the details", async () => {
    settings([...PROJECT_MODELS_DEFAULT]);
    const f = pc(study());
    await voice.respond("what about jagnar", "");
    const withDetail = f.turns.filter((t) => t.prompt.includes(KEPT));
    expect(withDetail[0]?.who).toBe("cloudflare");
    expect(f.spoken).not.toContain(projectSay("gemini"));
  });

  it("a study goes only to allowed models; nobody allowed = no study, said once and logged, no details sent", async () => {
    settings(["gemini"]);
    let f = pc(study({ state: "new", summary: "", material: "files..." }));
    await voice.respond("what about jagnar", "");
    expect(f.quiet).toEqual(["gemini"]);
    voice.endFinds();
    settings([]);
    f = pc(study({ state: "new", summary: "", material: "files..." }));
    await voice.respond("what about jagnar", "");
    expect(f.studies).toEqual(["p1"]);
    expect(f.quiet).toEqual([]);
    expect(f.saved).toEqual([]);
    expect(f.spoken.filter((s) => s === STUDY_NONE_SAY)).toHaveLength(1);
    expect(f.log.find((l) => l.route === "study")?.said).toBe(
      "Jagnar: not studied: no model allowed to get project details is set up",
    );
    // The turn is answered without the project's folder, and that is said once.
    expect(f.turns.some((t) => t.prompt.includes(FOLDER))).toBe(false);
    expect(f.turns.at(-1)?.prompt).toContain("project Jagnar");
    expect(f.spoken.filter((s) => s === PROJECT_NONE_SAY)).toHaveLength(1);
    await voice.respond("tell me more about it", "");
    expect(f.spoken.filter((s) => s === PROJECT_NONE_SAY)).toHaveLength(1);
    expect(f.spoken.filter((s) => s === STUDY_NONE_SAY)).toHaveLength(1);
  });

  it("studyChain leaves out the models not allowed; the defaults and the order of the hand-over", () => {
    const all = { gemini: true, cloudflare: true, free: true, local: true, claude: true };
    expect(studyChain(all)).toEqual(["gemini", "cloudflare", "local", "claude"]);
    expect(studyChain(all, ["free", "local"])).toEqual(["free", "local"]);
    expect(studyChain(all, [])).toEqual([]);
    expect(projectModelsOf(undefined)).toEqual(["claude", "local", "gemini", "cloudflare"]);
    expect(projectModelsOf({ project_models: ["free", "claude"] })).toEqual(["claude", "free"]);
    // The free models chosen and not allowed: the judge first, then the rest in order.
    expect(projectOrder(["free", "cloudflare", "gemini", "claude"], "gemini", PROJECT_MODELS_DEFAULT)).toEqual([
      "gemini",
      "cloudflare",
      "claude",
    ]);
    // The judge not allowed either: the next allowed in the chain.
    expect(projectOrder(["free", "cloudflare", "gemini", "local"], "gemini", ["local"])).toEqual(["local"]);
    expect(carriesProject([jagnar], "")).toBe(true);
    expect(carriesProject([{ kind: "task", id: "t", name: "check disks", detail: "daily" }], "")).toBe(false);
    expect(withoutProjectDetail([jagnar], `project Jagnar (${FOLDER})`)).toEqual({
      known: [{ kind: "project", id: "p1", name: "Jagnar" }],
      foundNow: "project Jagnar",
    });
  });

  it("the setting is saved and read back", async () => {
    const f = pc(study());
    void f;
    await voice.set({ project_models: ["local", "free"] });
    expect(vi.mocked(callThisPc)).toHaveBeenCalledWith("voice_set", {
      values: { project_models: ["local", "free"] },
    });
    expect(projectModelsOf(voice.status?.settings)).toEqual(["local", "free"]);
  });
});
