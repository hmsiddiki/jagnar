import { beforeEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { callThisPc } = await import("$lib/remote");
const { voice, VOICE_SYSTEM, parseReply } = await import("./voice.svelte");
import type { FindResult, FoundItem, FoundName } from "$lib/voiceFind";

const jagnar: FoundItem = { kind: "project", id: "p1", name: "Jagnar", detail: "/p/jagnar" };
const jagner: FoundItem = { kind: "project", id: "p5", name: "Jagner", detail: "/p/jagner" };

/**
 * A fake This PC: the model's replies in turn (prompts kept), a lookup that matches like the core (a learned answer
 * first, while its item still exists), the voice settings saved, and the voice log.
 */
function pc(replies: string[], lists: Record<string, FoundItem[]>) {
  const prompts: string[] = [];
  const finds: { name: string; kind: string }[] = [];
  const log: { heard: string; route: string; said: string }[] = [];
  let settings: { found_names: FoundName[]; claude_review_model: string } = {
    found_names: [],
    claude_review_model: "off",
  };
  const all = Object.values(lists).flat();
  vi.mocked(callThisPc).mockImplementation((async (cmd: string, args: Record<string, unknown>) => {
    if (cmd === "voice_answer") {
      prompts.push(String(args.prompt ?? ""));
      return { raw: replies.shift() ?? "", spoken: false, firstWordsMs: 1, totalMs: 1 };
    }
    if (cmd === "voice_find") {
      const name = String(args.name);
      finds.push({ name, kind: String(args.kind) });
      const key = name.toLowerCase();
      const learned = settings.found_names.find((p) => p.heard === key);
      const item = learned && all.find((i) => i.kind === learned.kind && i.id === learned.id);
      if (item) return { result: "found", items: [item], key, learned: true, gone: false } satisfies FindResult;
      const items = lists[key] ?? [];
      return {
        result: items.length === 0 ? "none" : items.length === 1 ? "found" : "ask",
        items,
        key,
        learned: false,
        gone: !!learned,
      } satisfies FindResult;
    }
    if (cmd === "voice_set") {
      settings = { ...settings, ...(args.values as object) };
      return { settings, running: false };
    }
    if (cmd === "voice_log_add") {
      log.push(args.turn as never);
      return null;
    }
    return cmd === "voice_see" ? { windows: [] } : [];
  }) as never);
  return { prompts, finds, log, settings: () => settings };
}

beforeEach(() => {
  voice.unsaid = "";
  voice.history = [];
  voice.pending = null;
  voice.endFinds();
  // One model talks and decides here (PLAN-VOICE-HANDS 39: the paid talker's reviewer is switched off).
  voice.status = { running: false, settings: { claude_review_model: "off" } } as never;
});

describe("the voice finds a project, plan, task, reminder or note by name (PLAN-VOICE-HANDS 23)", () => {
  it("the model is told about the lookup, and its reply is read", () => {
    expect(VOICE_SYSTEM).toContain('{"do":"find","name":"...","kind":"..."');
    expect(VOICE_SYSTEM).toContain("never find it again");
    expect(parseReply('{"do":"find","name":"Jagnar","kind":"project","say":"Give me a moment."}')).toEqual({
      do: "find",
      name: "Jagnar",
      kind: "project",
      say: "Give me a moment.",
    });
    expect(parseReply('{"do":"find","name":"x","kind":"folder"}')).toMatchObject({ do: "find", kind: "" });
  });

  it("one match: the same turn is answered again with it, and the lookup is in the log", async () => {
    const f = pc(
      ['{"do":"find","name":"jagnar","kind":"project"}', '{"do":"answer","say":"Jagnar is your editor project."}'],
      { jagnar: [jagnar] },
    );
    const r = await voice.respond("what is the jagnar project", "");
    expect(r).toMatchObject({ do: "answer", say: "Jagnar is your editor project." });
    expect(f.finds).toEqual([{ name: "jagnar", kind: "project" }]);
    expect(f.prompts[1]).toContain("Found just now in Jagnar's lists for these words");
    expect(f.prompts[1]).toContain("project Jagnar (/p/jagnar)");
    expect(f.log.find((t) => t.route === "find")?.said).toContain('heard "jagnar" (project): found project Jagnar');
    expect(voice.known.map((k) => k.id)).toEqual(["p1"]);
  });

  it("found once, it stays known for the talk: in the next prompts and never looked up again; cleared after", async () => {
    const f = pc(
      [
        '{"do":"find","name":"jagnar"}',
        '{"do":"answer","say":"It is your editor."}',
        '{"do":"answer","say":"Yes, it has plans."}',
        '{"do":"find","name":"Jagnar"}',
        '{"do":"answer","say":"Still your editor."}',
      ],
      { jagnar: [jagnar] },
    );
    await voice.respond("tell me about jagnar", "");
    await voice.respond("does it have plans", "");
    expect(f.prompts[2]).toContain("Known in this talk");
    expect(f.prompts[2]).toContain("- project Jagnar (/p/jagnar)");
    await voice.respond("and jagnar again", "");
    expect(f.finds).toHaveLength(1);
    expect(f.log.some((t) => t.route === "find" && t.said.includes("known in this talk"))).toBe(true);
    voice.endFinds();
    expect(voice.known).toEqual([]);
  });

  it("a goodbye ends the talk and forgets what was found", async () => {
    pc(['{"do":"find","name":"jagnar"}', '{"do":"answer","say":"ok"}', '{"do":"end","say":"Bye."}'], {
      jagnar: [jagnar],
    });
    await voice.respond("tell me about jagnar", "");
    expect(voice.known).toHaveLength(1);
    await voice.respond("bye", "");
    expect(voice.known).toEqual([]);
  });

  it("a goodbye also stops following the chat: no more reading its answers or writing its box (owner 2026-12-22)", async () => {
    pc(['{"do":"end","say":"Bye."}'], {});
    voice.chatFollow = { window: "main", read: true, voiceOf: "yes" };
    await voice.respond("stop talking for the chat, goodbye", "");
    expect(voice.chatFollow).toBeNull();
  });

  it("nothing found: it says it does not know that one yet", async () => {
    const f = pc(['{"do":"find","name":"Dhaka Post","kind":"project"}'], {});
    const r = await voice.respond("what about the dhaka post project", "");
    expect(r).toEqual({ do: "answer", say: "I do not know Dhaka Post yet." });
    expect(f.prompts).toHaveLength(1);
    expect(f.log.find((t) => t.route === "find")?.said).toContain("nothing found");
    expect(voice.history.at(-1)?.said).toBe("I do not know Dhaka Post yet.");
  });

  it("names that sound alike: it asks which one, naming them, and never guesses", async () => {
    const f = pc(['{"do":"find","name":"jagnar"}'], { jagnar: [jagnar, jagner] });
    const r = await voice.respond("open the jagnar notes", "");
    expect(r).toEqual({ do: "answer", say: "Jagnar or Jagner?" });
    expect(voice.pending).toMatchObject({ act: "question", target: "find", options: ["Jagnar", "Jagner"] });
    expect(voice.known).toEqual([]);
    expect(f.log.find((t) => t.route === "find")?.said).toContain("asked Jagnar or Jagner?");
  });

  it("the answer is learned and the first words answered with it; the same words pick directly next time", async () => {
    const f = pc(
      [
        '{"do":"find","name":"jagnar"}',
        '{"do":"pick","answer":"Jagner"}',
        '{"do":"answer","say":"Jagner is the old one."}',
      ],
      { jagnar: [jagnar, jagner] },
    );
    await voice.respond("tell me about jagnar", "");
    const r = await voice.respond("the second one, jagner", "");
    expect(r).toMatchObject({ do: "answer", say: "Jagner is the old one." });
    expect(f.prompts[1]).toContain("You asked the user a question with choices (Jagnar; Jagner)");
    expect(f.prompts[2]).toContain("The user says now: tell me about jagnar");
    expect(f.prompts[2]).toContain("project Jagner (/p/jagner)");
    expect(voice.pending).toBeNull();
    expect(f.settings().found_names).toEqual([{ heard: "jagnar", kind: "project", id: "p5", name: "Jagner" }]);
    expect(f.log.some((t) => t.route === "find" && t.said.includes('kept for "jagnar"'))).toBe(true);

    // A new talk: the same heard form is found directly, no question.
    voice.endFinds();
    f.prompts.length = 0;
    const replies = ['{"do":"find","name":"jagnar"}', '{"do":"answer","say":"Jagner again."}'];
    const g = pc(replies, { jagnar: [jagnar, jagner] });
    await voice.set({ found_names: f.settings().found_names });
    const r2 = await voice.respond("what about jagnar", "");
    expect(r2).toMatchObject({ do: "answer", say: "Jagner again." });
    expect(voice.pending).toBeNull();
    expect(g.log.find((t) => t.route === "find")?.said).toContain("found project Jagner (/p/jagner) (answered before)");
  });

  it("an unclear answer asks again, the question still waiting", async () => {
    pc(['{"do":"find","name":"jagnar"}', '{"do":"pick","answer":"the other one"}'], { jagnar: [jagnar, jagner] });
    await voice.respond("tell me about jagnar", "");
    const r = await voice.respond("the other one", "");
    expect(r).toEqual({ do: "answer", say: "Which one: Jagnar or Jagner?" });
    expect(voice.pending?.target).toBe("find");
  });

  it("a forgotten pair asks again", async () => {
    const f = pc(['{"do":"find","name":"jagnar"}'], { jagnar: [jagnar, jagner] });
    await voice.set({ found_names: [{ heard: "jagnar", kind: "project", id: "p5", name: "Jagner" }] });
    await voice.forgetFoundName("jagnar");
    expect(f.settings().found_names).toEqual([]);
    const r = await voice.respond("tell me about jagnar", "");
    expect(r).toEqual({ do: "answer", say: "Jagnar or Jagner?" });
  });

  it("a learned item that is gone asks again, and its pair is forgotten", async () => {
    const f = pc(['{"do":"find","name":"jagnar"}'], { jagnar: [jagnar, jagner] });
    await voice.set({ found_names: [{ heard: "jagnar", kind: "project", id: "p9", name: "Jagnar old" }] });
    const r = await voice.respond("tell me about jagnar", "");
    expect(r).toEqual({ do: "answer", say: "Jagnar or Jagner?" });
    await vi.waitFor(() => expect(f.settings().found_names).toEqual([]));
  });

  it("the end of a talk drops a question left unanswered", async () => {
    pc(['{"do":"find","name":"jagnar"}'], { jagnar: [jagnar, jagner] });
    await voice.respond("tell me about jagnar", "");
    expect(voice.pending?.target).toBe("find");
    voice.endFinds();
    expect(voice.pending).toBeNull();
    expect(voice.findAsk).toBeNull();
  });
});
