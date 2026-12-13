import { afterEach, describe, expect, it, vi } from "vitest";

vi.mock("@tauri-apps/api/core", () => ({ Channel: class {}, invoke: vi.fn() }));
vi.mock("$lib/remote", () => ({
  callThisPc: vi.fn(),
  machineName: () => "",
  onThisPcLinkEnd: vi.fn(),
  shownMachine: () => null,
}));

const { isFront } = await import("./windowStateFollow");

describe("the window tells whether it is in front", () => {
  afterEach(() => vi.unstubAllGlobals());

  it("is front when the document has focus, not when it has none or cannot tell", () => {
    vi.stubGlobal("document", { hasFocus: () => true });
    expect(isFront()).toBe(true);
    vi.stubGlobal("document", { hasFocus: () => false });
    expect(isFront()).toBe(false);
    vi.stubGlobal("document", {});
    expect(isFront()).toBe(false);
  });
});
