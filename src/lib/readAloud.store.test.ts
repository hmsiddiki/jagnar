import { describe, expect, it, vi } from "vitest";

const spoken: { text: string; onend: (() => void) | null }[] = [];
const cancel = vi.fn();
vi.stubGlobal(
  "SpeechSynthesisUtterance",
  class {
    onend: (() => void) | null = null;
    onerror: (() => void) | null = null;
    constructor(public text: string) {}
  },
);
vi.stubGlobal("speechSynthesis", { speak: (u: { text: string; onend: () => void }) => spoken.push(u), cancel });
vi.mock("$lib/platform.svelte", () => ({ platform: { os: "macos" } }));
vi.mock("$lib/remote", () => ({ callThisPc: vi.fn() }));

const { readAloud, speechParts } = await import("./readAloud.svelte");

describe("the chat's speaker (step 56)", () => {
  it("splits long text by paragraph, then by sentence", () => {
    expect(speechParts("One.\n\nTwo.")).toEqual(["One.", "Two."]);
    const long = "First sentence here. Second one is here too. Third goes last.";
    expect(speechParts(long, 30)).toEqual(["First sentence here.", "Second one is here too.", "Third goes last."]);
  });

  it("reads the answer as plain words, and stops when pressed again", () => {
    readAloud.toggle("## Done\n\n```ts\nx()\n```\n\nAll **good**.");
    expect(readAloud.speaking).toBe(true);
    expect(spoken.map((u) => u.text)).toEqual(["Done", "Code block skipped.", "All good."]);
    readAloud.toggle("again");
    expect(readAloud.speaking).toBe(false);
    expect(cancel).toHaveBeenCalled();
    expect(spoken).toHaveLength(3);
  });

  it("is no longer speaking when the last part ends; an old run's end changes nothing", () => {
    spoken.length = 0;
    readAloud.toggle("First.");
    const old = spoken[0];
    readAloud.stop();
    readAloud.toggle("Second.");
    old.onend?.();
    expect(readAloud.speaking).toBe(true);
    spoken[1].onend?.();
    expect(readAloud.speaking).toBe(false);
  });
});
