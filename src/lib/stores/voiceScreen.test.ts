import { describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn(), onThisPcLinkEnd: vi.fn() }));
vi.mock("./brain.svelte", () => ({ freeDecide: vi.fn() }));
vi.mock("./settings.svelte", () => ({
  settings: {
    value: {
      brain: {
        providers: [{ id: "openrouter", kind: "openrouter", url: "https://openrouter.ai/api/v1", name: "OpenRouter" }],
        models: [],
      },
    },
  },
}));
vi.mock("$lib/stores/masters.svelte", () => ({ masters: { tree: [] }, displayName: () => "", parentOf: () => null }));
vi.mock("$lib/stores/switcher.svelte", () => ({ switcher: { shown: null } }));
vi.mock("$lib/stores/runner.svelte", () => ({ runner: { running: false } }));

const { parseReply, screenReaderArgs, VOICE_SYSTEM } = await import("./voice.svelte");

describe("V3: jobs on the screen", () => {
  it("hands a task on the computer to the screen with its whole goal", () => {
    expect(
      parseReply('{"do":"screen","goal":"reply to the last email from Rahim: thanks, see you Monday","say":"On it."}'),
    ).toEqual({ do: "screen", goal: "reply to the last email from Rahim: thanks, see you Monday", say: "On it." });
    // No goal: nothing to do on the screen, so the words are said.
    expect(parseReply('{"do":"screen","goal":"","say":"Which email?"}')).toEqual({ do: "answer", say: "Which email?" });
  });

  it("tells the model never to refuse what a person could do on screen", () => {
    expect(VOICE_SYSTEM).toContain('{"do":"screen"');
    expect(VOICE_SYSTEM).toContain("Never say you cannot do something a person could do on screen");
  });

  it("asks the reader the user chose (Claude Code Sonnet unless set)", () => {
    expect(screenReaderArgs("")).toEqual({ via: "auto" });
    expect(screenReaderArgs("", ["llava:7b", "qwen3.5:2b"])).toEqual({ via: "auto", text: "qwen3.5:2b" });
    expect(screenReaderArgs("", ["qwen2.5-coder:3b", "qwen3:4b"])).toEqual({ via: "auto", text: "qwen3:4b" });
    expect(screenReaderArgs("", ["qwen2.5-coder:3b"])).toEqual({ via: "auto" });
    // NVIDIA never reads the screen (PLAN-ASSISTANT 1): its choice gets the automatic chain.
    expect(screenReaderArgs("online:nvidia/nemotron-3.5-super-vl-120b-a12b")).toEqual({ via: "auto" });
    expect(screenReaderArgs("claude:opus")).toEqual({ via: "claude", model: "opus" });
    expect(screenReaderArgs("local:qwen2.5vl:7b")).toEqual({ via: "local", model: "qwen2.5vl:7b" });
    expect(screenReaderArgs("online:openrouter/google/gemini-2.5-flash")).toEqual({
      via: "online",
      model: "google/gemini-2.5-flash",
      endpoint: { id: "openrouter", kind: "openrouter", url: "https://openrouter.ai/api/v1" },
    });
    // A provider that is gone: no model, so the master says none was chosen.
    expect(screenReaderArgs("online:gone/x")).toEqual({ via: "online", model: "" });
  });
});

describe("who the voice is", () => {
  it("says it is Jagnar, made by the Jagnar Team, names HM Siddiki only when asked deeper, and never a model's maker", async () => {
    const { JAGNAR_IDENTITY } = await import("./voice.svelte");
    expect(VOICE_SYSTEM).toContain(JAGNAR_IDENTITY);
    expect(JAGNAR_IDENTITY).toContain("you are Jagnar, made by the Jagnar Team (jagnar.com)");
    expect(JAGNAR_IDENTITY).toContain(
      "Only when asked deeper (which person, who is behind the Jagnar Team, who founded it), say HM Siddiki.",
    );
    expect(JAGNAR_IDENTITY).toContain("Never name a company, model or AI product as your maker");
    expect(VOICE_SYSTEM.split("\n")[1]).toBe(JAGNAR_IDENTITY);
    expect(VOICE_SYSTEM.toLowerCase()).not.toContain("anthropic");
  });

  it("never opens an answer by saying who it is when nobody asked (Windows log 2026-12-22)", async () => {
    const { JAGNAR_IDENTITY } = await import("./voice.svelte");
    expect(JAGNAR_IDENTITY).toContain("Never start an answer by saying who you are or who made you unless asked");
  });

  it("the quick talker passes words meant for the chat and answers that say something is being done now", async () => {
    const { TALKER_RULE } = await import("./voice.svelte");
    expect(TALKER_RULE).toContain("anything meant for the chat or the agent in it");
    expect(TALKER_RULE).toContain("was done or is being done now");
    // Windows log 2026-12-23: "tell the chat to check it" became a new worker job.
    expect(VOICE_SYSTEM).toContain(
      'Words to tell, ask or send to the chat open on the screen are "chat", never "work"',
    );
  });
});

describe("the voice knows what is open", () => {
  it("lists open windows briefly for the model", async () => {
    const { windowLines } = await import("./voice.svelte");
    expect(
      windowLines([
        { title: "PageSpeed Insights - Vivaldi", app: "vivaldi.exe" },
        { title: "", app: "x.exe" },
        { title: "Notes", app: "notepad.exe", minimized: true },
      ]),
    ).toBe("- PageSpeed Insights - Vivaldi (vivaldi)\n- Notes (notepad, minimized)");
    expect(windowLines([{ title: "a".repeat(200), app: "b" }])).toBe(`- ${"a".repeat(120)}… (b)`);
  });

  it("sends tasks in a named app or on something already open to the screen, and never says it cannot see", () => {
    expect(VOICE_SYSTEM).toContain('Also use "screen" whenever the user names the app to do it in');
    expect(VOICE_SYSTEM).toContain("Never say you cannot see the user's screen.");
    expect(VOICE_SYSTEM).toContain(
      'Use "pc" only for a plain open or find with no app named and nothing related open.',
    );
  });
});

describe("the routing guard (a second PageSpeed tab in Vivaldi, 2026-12-04)", () => {
  const vivaldi = [{ title: "PageSpeed Insights - Vivaldi", app: "vivaldi.exe" }];
  const open = {
    do: "pc" as const,
    act: "open_url" as const,
    target: "https://pagespeed.web.dev/",
    say: "Opening it.",
  };

  it("sends an open in a named app to the screen", async () => {
    const { toScreenWhenNeeded } = await import("./voice.svelte");
    const r = toScreenWhenNeeded(open, "", "Open PageSpeed Insights in Vivaldi", []);
    expect(r.do).toBe("screen");
    expect(r.do === "screen" && r.goal).toContain("already open");
  });

  it("sends an open of a site already open in a window to the screen", async () => {
    const { toScreenWhenNeeded } = await import("./voice.svelte");
    expect(toScreenWhenNeeded(open, "", "open page speed insights", vivaldi).do).toBe("screen");
    // Nothing related open and no app named: the quick open stays.
    expect(
      toScreenWhenNeeded(open, "", "open page speed insights", [{ title: "Inbox - Gmail", app: "vivaldi.exe" }]),
    ).toBe(open);
    const yt = { ...open, target: "https://www.youtube.com" };
    expect(toScreenWhenNeeded(yt, "", "open youtube", vivaldi)).toBe(yt);
  });

  it("sends an empty app action to the screen, and leaves other replies alone", async () => {
    const { toScreenWhenNeeded, siteName } = await import("./voice.svelte");
    const said = { do: "answer" as const, say: "Opening it." };
    expect(toScreenWhenNeeded(said, '{"do":"app","action":"","say":"Opening it."}', "open it in vivaldi", []).do).toBe(
      "screen",
    );
    expect(toScreenWhenNeeded(said, '{"do":"answer","say":"Opening it."}', "hello", vivaldi)).toBe(said);
    const spotify = { do: "pc" as const, act: "open_app" as const, target: "Spotify", say: "" };
    expect(toScreenWhenNeeded(spotify, "", "open spotify", [{ title: "Spotify Premium", app: "Spotify.exe" }]).do).toBe(
      "screen",
    );
    expect(siteName("https://www.youtube.com/watch?v=1")).toBe("youtube");
    expect(siteName("pagespeed.web.dev")).toBe("pagespeed");
  });
});

describe("Look into it: files without the screen (owner 2026-12-05)", () => {
  it("hands a question about files to the read-only helper with its whole question", () => {
    expect(
      parseReply('{"do":"look","goal":"does E:/Projects/jagnar have an extension system?","say":"Let me look."}'),
    ).toEqual({ do: "look", goal: "does E:/Projects/jagnar have an extension system?", say: "Let me look." });
    // No question: nothing to look into, so the words are said.
    expect(parseReply('{"do":"look","goal":"","say":"Which folder?"}')).toEqual({ do: "answer", say: "Which folder?" });
  });

  it("says a long wait only after about 30 s, then every 30 to 50 s, never at an exact beat", async () => {
    const { stillLookingAfter } = await import("./voice.svelte");
    expect(stillLookingAfter(true, () => 0)).toBe(27_000);
    expect(stillLookingAfter(true, () => 1)).toBe(33_000);
    expect(stillLookingAfter(false, () => 0)).toBe(30_000);
    expect(stillLookingAfter(false, () => 1)).toBe(50_000);
  });

  it("tells the voice to do without the screen whatever can be done without it", () => {
    expect(VOICE_SYSTEM).toContain('{"do":"look"');
    expect(VOICE_SYSTEM).toContain("whatever can be done without the screen is done without it");
    expect(VOICE_SYSTEM).toContain("Never say you cannot read files.");
    // A question about "my Jagnar project" went out as qpfixbase, the project open then (2026-12-06).
    expect(VOICE_SYSTEM).toContain("never put the open project or another name in place of what they named");
  });
  it("never opens a part of Jagnar for words that name a browser", async () => {
    const { toScreenWhenNeeded } = await import("./voice.svelte");
    const app = { do: "app" as const, action: "settings:backups", say: "Opening backups." };
    expect(toScreenWhenNeeded(app, "", "open backup post in browser", []).do).toBe("screen");
    expect(toScreenWhenNeeded(app, "", "open backup post in chrome", []).do).toBe("screen");
    expect(toScreenWhenNeeded(app, "", "open the backup settings", [])).toBe(app);
  });
});

describe("isOwnWords", () => {
  it("knows its own line heard back, also a little misheard", async () => {
    const { isOwnWords } = await import("./voice.svelte");
    const said = "Sure! What would you like me to do next?";
    expect(isOwnWords("Sure, what would you like me to do next", said)).toBe(true);
    expect(isOwnWords("what would you like me to do next", said)).toBe(true);
    expect(isOwnWords("Sure what would you like to do next", said)).toBe(true);
    expect(isOwnWords("yes go on", said)).toBe(false);
    expect(isOwnWords("open Dhaka Post in the browser", said)).toBe(false);
    expect(isOwnWords("do next", said)).toBe(false);
    expect(isOwnWords("search in your browser", "Shall I search in your browser?")).toBe(false);
  });
});

describe("the talk the model sees", () => {
  it("keeps what it did, not only what it said (it opened Dhaka Post and then said it had opened nothing)", async () => {
    const { turnSaid, talkSoFar } = await import("./voice.svelte");
    const did = turnSaid({ do: "pc", act: "open_url", target: "https://www.dhakapost.com", say: "Opening it." });
    expect(did).toContain("https://www.dhakapost.com");
    expect(did).toContain("Opening it.");
    expect(turnSaid({ do: "ignore" })).toBe("");
    const talk = talkSoFar([{ user: "Open Dhaka Post in the browser.", said: did }]);
    expect(talk).toContain("User: Open Dhaka Post in the browser.");
    expect(talk).toContain("dhakapost.com");
  });

  it("never grows big: the last turns whole, earlier ones short, the oldest dropped", async () => {
    const { talkSoFar, TALK_KEPT } = await import("./voice.svelte");
    const long = "word ".repeat(100);
    const history = Array.from({ length: 50 }, (_, i) => ({ user: `turn ${i} ${long}`, said: long }));
    const talk = talkSoFar(history);
    expect(talk).not.toContain("turn 0 ");
    expect(talk).toContain(`turn ${50 - TALK_KEPT} `);
    expect(talk).toContain("turn 49 ");
    expect(talk.length).toBeLessThan(6 * 2 * 520 + 24 * 160);
  });

  it("knows a reply with only thinking in it from one with an answer", async () => {
    const { hasReply } = await import("./voice.svelte");
    expect(hasReply(`The user said "It is not". I'm not sure what they're referring to.`)).toBe(false);
    expect(hasReply('{"do":"answer","say":"OK."}')).toBe(true);
    expect(hasReply('{"do":"answer","say":"Half a sent')).toBe(true);
  });
});
