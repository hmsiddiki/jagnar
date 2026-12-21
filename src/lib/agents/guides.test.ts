import { describe, expect, it } from "vitest";
import {
  BUILT_IN_GUIDES,
  changes,
  noneAnswered,
  jsonIn,
  parseGuides,
  recommend,
  sizeOf,
  suggestLocal,
  updatePrompt,
  type FoundModel,
} from "./guides";

const free = (name: string, context = 128_000, extra: Partial<FoundModel> = {}): FoundModel => ({
  id: `openrouter/${name}`,
  endpoint: "openrouter",
  name,
  local: false,
  free: true,
  tools: true,
  context,
  ...extra,
});

describe("setup guides", () => {
  it("ship valid guides for Ollama, OpenRouter, OmniRoute and Cloudflare", () => {
    const parsed = parseGuides({ guides: BUILT_IN_GUIDES });
    expect(Array.isArray(parsed)).toBe(true);
    expect((parsed as unknown[]).length).toBe(4);
  });

  it("refuse an update that is unsafe or broken", () => {
    const g = structuredClone(BUILT_IN_GUIDES[0]);
    const bad = (change: (x: typeof g) => void) => {
      const c = structuredClone(g);
      change(c);
      return parseGuides({ guides: [c] });
    };
    expect(bad((x) => (x.provider = "evil"))).toMatch(/Unknown provider/);
    expect(bad((x) => (x.checkedOn = "yesterday"))).toMatch(/date/);
    expect(bad((x) => (x.steps[0].url = "javascript:alert(1)"))).toMatch(/not a web address/);
    expect(bad((x) => (x.steps[0].url = "http://example.com"))).toMatch(/not a web address/);
    expect(bad((x) => (x.steps[1] = { title: "Run", text: "x", action: "copy", command: "a\nrm -rf /" }))).toMatch(
      /one line/,
    );
    expect(bad((x) => (x.steps[0].action = "delete" as never))).toMatch(/unknown action/);
    expect(parseGuides(null)).toMatch(/No guides/);
  });

  it("read an agent's answer, even wrapped in text, and say what changed", () => {
    const next = structuredClone(BUILT_IN_GUIDES[0]);
    next.checkedOn = "2027-01-02";
    next.steps[4].text = "New text.";
    const answer = "Here you go:\n```json\n" + JSON.stringify({ guides: [next] }) + "\n```";
    const parsed = parseGuides(jsonIn(answer));
    expect(Array.isArray(parsed)).toBe(true);
    expect(changes(BUILT_IN_GUIDES[0], (parsed as typeof BUILT_IN_GUIDES)[0])).toBe("1 changed");
    expect(updatePrompt(BUILT_IN_GUIDES, "2027-01-02")).toContain("Set checkedOn to 2027-01-02");
  });
});

describe("recommending free models", () => {
  it("reads sizes from names", () => {
    expect(sizeOf("qwen3-coder-30b-a3b:free")).toBe(30);
    expect(sizeOf("liquid/lfm-3-1.7b:free")).toBe(1.7);
    expect(sizeOf("deepseek-chat")).toBe(0);
  });

  it("prefers coding and larger models, leaves tiny and toolless ones out, keeps the free router last", () => {
    const picks = recommend([
      free("openrouter/free"),
      free("liquid/lfm-3-1.7b:free"),
      free("google/gemma-4-31b-it:free", 262_144),
      free("cohere/north-mini-code:free", 256_000),
      free("big/thing-550b:free", 1_000_000, { tools: false }),
      free("paid/model", 128_000, { free: false }),
    ]);
    expect(picks.map((p) => p.model.name)).toEqual([
      "google/gemma-4-31b-it:free",
      "cohere/north-mini-code:free",
      "openrouter/free",
    ]);
    expect(picks[0].reasons).toContain("large (31B)");
  });

  it("puts OmniRoute's coding route first and learns from finished turns", () => {
    const picks = recommend([free("auto/coding"), free("a/x-coder-7b:free")]);
    expect(picks[0].model.name).toBe("auto/coding");
    const learned = recommend([free("a/m-30b:free"), free("b/m-30b:free")], {
      "openrouter/b/m-30b:free": { turns: 10, finished: 10 },
      "openrouter/a/m-30b:free": { turns: 10, finished: 2 },
    });
    expect(learned[0].model.name).toBe("b/m-30b:free");
  });
});

describe("local models for this computer", () => {
  it("fits a coder and a thinking model to the graphics card", () => {
    const s = suggestLocal({
      ramGb: 15.3,
      gpu: { name: "RTX 3050 Ti", vramGb: 4, kind: "nvidia" },
      os: "windows",
      arch: "x86_64",
    });
    expect(s.coder?.model.name).toBe("qwen2.5-coder:3b");
    expect(s.chat?.model.name).toBe("qwen3:4b");
    expect(s.chat?.fast).toBe(true);
  });

  it("uses bigger models with a big card, and slower memory-only ones without a card", () => {
    const big = suggestLocal({
      ramGb: 64,
      gpu: { name: "RTX 4090", vramGb: 24, kind: "nvidia" },
      os: "linux",
      arch: "x86_64",
    });
    expect(big.coder?.model.name).toBe("qwen3-coder:30b");
    expect(big.chat?.model.name).toBe("qwen3.8:27b");
    const none = suggestLocal({ ramGb: 16, gpu: null, os: "windows", arch: "x86_64" });
    expect(none.coder?.fast).toBe(false);
    expect(none.coder?.model.name).toBe("qwen2.5-coder:7b");
    expect(suggestLocal({ ramGb: 1, gpu: null, os: "linux", arch: "x86_64" }).coder).toBeNull();
  });
});

describe("free models through OmniRoute", () => {
  it("ranks frontier models first, though their names carry no size", () => {
    const omni = (name: string) => ({ ...free(name), id: `omniroute/${name}`, endpoint: "omniroute" });
    const picks = recommend([
      omni("antigravity/gemini-3.8-flash-high"),
      omni("antigravity/gpt-oss-120b-medium"),
      omni("antigravity/claude-opus-4-6-thinking"),
      omni("antigravity/claude-sonnet-4-6"),
      omni("antigravity/gemini-3.1-flash-lite"),
    ]);
    expect(picks.map((p) => p.model.name)).toEqual([
      "antigravity/claude-sonnet-4-6",
      "antigravity/claude-opus-4-6-thinking",
      "antigravity/gpt-oss-120b-medium",
    ]);
    expect(picks[0].reasons).toContain("a frontier model");
  });
});

describe("telling the truth about local models", () => {
  it("says a 4 GB card is for questions, a 24 GB card for coding, and too little memory for none", async () => {
    const { localVerdict } = await import("./guides");
    const laptop = localVerdict({
      ramGb: 15.3,
      gpu: { name: "RTX 3050 Ti", vramGb: 4, kind: "nvidia" },
      os: "windows",
      arch: "x86_64",
    });
    expect(laptop.level).toBe("questions");
    expect(laptop.text).toContain("not good enough for real coding");
    expect(
      localVerdict({ ramGb: 64, gpu: { name: "RTX 4090", vramGb: 24, kind: "nvidia" }, os: "linux", arch: "x86_64" })
        .level,
    ).toBe("coding");
    expect(localVerdict({ ramGb: 1, gpu: null, os: "linux", arch: "x86_64" }).level).toBe("none");
  });
});

// w2 (Windows drive): the free AI setup went on to "Done ... with 0 models" when every test failed.
describe("noneAnswered", () => {
  it("says why once, not once per model", () => {
    const limit = "OpenRouter's free daily limit is used up; it starts again tomorrow";
    const text = noneAnswered([`did not answer: ${limit}`, `did not answer: ${limit}`, ""]);
    expect(text).toContain("None of the free models passed the test");
    expect(text.split(limit).length - 1).toBe(1);
    expect(noneAnswered([])).toBe(
      "None of the free models passed the test (a short task: read a file, answer with its words), so none was added. Try again later, or add another provider.",
    );
  });
});

describe("O2-A one-yes free AI setup", () => {
  it("names every part and each install's exact command, and the admin prompt", async () => {
    const { oneYesQuestion } = await import("./guides");
    const q = oneYesQuestion({
      place: "This PC",
      local: true,
      localGb: 7.4,
      openrouter: true,
      openrouterKept: false,
      omniroute: true,
      installs: [
        { name: "Ollama", line: "winget install Ollama.Ollama", admin: true },
        { name: "OmniRoute", line: "npm install -g omniroute", admin: false },
      ],
    });
    expect(q).toContain("models on This PC through Ollama (7.4 GB");
    expect(q).toContain("your browser opens once for you to sign in");
    expect(q).toContain("First it installs Ollama, OmniRoute:");
    expect(q).toContain("winget install Ollama.Ollama");
    expect(q).toContain("npm install -g omniroute");
    expect(q).toContain("someone there has to click Yes");
    expect(q).not.toContain("password");
  });

  it("o2a-3: ticks local models only where they are good enough for coding, and names Linux's password", async () => {
    const { localTicked, oneYesQuestion } = await import("./guides");
    expect(localTicked("coding", false, true)).toBe(true);
    expect(localTicked("coding", true, false)).toBe(true);
    expect(localTicked("coding", false, false)).toBe(false);
    expect(localTicked("questions", true, true)).toBe(false);
    expect(localTicked("none", true, true)).toBe(false);
    expect(localTicked(undefined, true, true)).toBe(false);
    const q = oneYesQuestion({
      place: "neel-X390",
      local: true,
      localGb: 20,
      openrouter: false,
      openrouterKept: false,
      omniroute: false,
      installs: [{ name: "Ollama", line: "curl -fsSL https://ollama.com/install.sh | sh", admin: false }],
    });
    expect(q).toContain("asks for neel-X390's password once");
  });

  it("says nothing of installs or sign-ins that are not needed", async () => {
    const { oneYesQuestion } = await import("./guides");
    const q = oneYesQuestion({
      place: "vps1",
      local: false,
      localGb: 0,
      openrouter: true,
      openrouterKept: true,
      omniroute: false,
      installs: [],
    });
    expect(q).toContain("a key is already kept");
    expect(q).not.toContain("installs");
    expect(q).not.toContain("Ollama");
    expect(q).not.toContain("click Yes");
  });
});

describe("O2-C rankModels", () => {
  it("puts online first, then the note's word on tool calls, then quality, then speed", async () => {
    const { rankModels } = await import("./guides");
    const models = [
      { id: "ollama/qwen3-coder:30b", local: true },
      { id: "openrouter/slow-big", local: false },
      { id: "openrouter/fast-big", local: false },
      { id: "omniroute/flaky", local: false },
      { id: "openrouter/small", local: false },
    ];
    const facts: Record<string, { secs?: number; tools?: "reliable" | "unreliable" | ""; score?: number }> = {
      "ollama/qwen3-coder:30b": { secs: 2, tools: "reliable", score: 30 },
      "openrouter/slow-big": { secs: 20, score: 26 },
      "openrouter/fast-big": { secs: 4, score: 24 },
      "omniroute/flaky": { secs: 1, tools: "unreliable", score: 40 },
      "openrouter/small": { secs: 1, score: 8 },
    };
    expect(rankModels(models, (id) => facts[id] ?? {}).map((m) => m.id)).toEqual([
      "openrouter/fast-big",
      "openrouter/slow-big",
      "openrouter/small",
      "omniroute/flaky",
      "ollama/qwen3-coder:30b",
    ]);
    // Nothing known: the order stays.
    expect(rankModels(models.slice(1, 3), () => ({})).map((m) => m.id)).toEqual([
      "openrouter/slow-big",
      "openrouter/fast-big",
    ]);
  });
});
