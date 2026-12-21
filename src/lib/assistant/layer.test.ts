import { describe, expect, it } from "vitest";
import { bigFaceShown, frontClick, layerSize, mayAutoFloat, miniSpot, RECENT_MS, type LayerInput } from "./layer";

const NOW = 10_000_000;
const base: LayerInput = {
  enabled: true,
  ownWindowOpen: false,
  handPick: null,
  grown: false,
  busy: false,
  consoleShown: true,
  used: { plan: 0, console: 0 },
  now: NOW,
};
const at = (over: Partial<LayerInput>): LayerInput => ({ ...base, ...over });

describe("assistant layer size", () => {
  it("is Full while nothing goes on and the user does not work on the right side", () => {
    expect(layerSize(base)).toBe("full");
  });

  it("is hidden when switched off or while its own window is open, even with a hand pick", () => {
    expect(layerSize(at({ enabled: false, handPick: "full" }))).toBe("hidden");
    expect(layerSize(at({ ownWindowOpen: true, handPick: "full" }))).toBe("hidden");
  });

  it("docks over the console when a plan run or a voice job starts", () => {
    expect(layerSize(at({ busy: true }))).toBe("docked");
  });

  it("docks at once when the user clicks into the plan (the console is free)", () => {
    expect(layerSize(at({ used: { plan: NOW - 1000, console: 0 } }))).toBe("docked");
  });

  it("becomes Mini when the user works in the console, so the console is never covered", () => {
    expect(layerSize(at({ used: { plan: 0, console: NOW - 1000 } }))).toBe("mini");
    expect(layerSize(at({ busy: true, used: { plan: 0, console: NOW - 1000 } }))).toBe("mini");
  });

  it("becomes Mini when plan and console are used together", () => {
    expect(layerSize(at({ used: { plan: NOW - 1000, console: NOW - 30_000 } }))).toBe("mini");
  });

  it("goes back to the plan's size when the console was used long before", () => {
    expect(layerSize(at({ used: { plan: NOW - 1000, console: NOW - 200_000 } }))).toBe("docked");
  });

  it("never docks over the plan when the console is hidden", () => {
    expect(layerSize(at({ consoleShown: false, used: { plan: NOW - 1000, console: 0 } }))).toBe("mini");
    expect(layerSize(at({ consoleShown: false, busy: true }))).toBe("mini");
  });

  it("comes back to Full after a while without work and nothing going on", () => {
    expect(layerSize(at({ used: { plan: NOW - RECENT_MS - 1, console: NOW - RECENT_MS - 1 } }))).toBe("full");
  });

  it("keeps a size picked by hand, whatever the user does", () => {
    expect(layerSize(at({ handPick: "full", busy: true, used: { plan: NOW, console: NOW } }))).toBe("full");
    expect(layerSize(at({ handPick: "hidden" }))).toBe("hidden");
  });

  it("grows to Full when the Mini is clicked", () => {
    expect(layerSize(at({ grown: true, used: { plan: 0, console: NOW - 1000 } }))).toBe("full");
  });
});

describe("mini spot", () => {
  it("sits away from the place used last", () => {
    expect(miniSpot({ consoleShown: true, used: { plan: 5, console: 9 } })).toBe("high");
    expect(miniSpot({ consoleShown: true, used: { plan: 9, console: 5 } })).toBe("low");
    expect(miniSpot({ consoleShown: false, used: { plan: 9, console: 5 } })).toBe("high");
  });
});

describe("the sidebar face is plain while a big face shows (owner 2026-12-21)", () => {
  it("a big face shows in the window (full or docked), its own window or flying", () => {
    expect(bigFaceShown("full", false, false)).toBe(true);
    expect(bigFaceShown("docked", false, false)).toBe(true);
    expect(bigFaceShown("hidden", true, false)).toBe(true);
    expect(bigFaceShown("hidden", false, true)).toBe(true);
  });

  it("no big face while the layer is Mini or hidden and nothing else is open: the sidebar gets the full movement", () => {
    expect(bigFaceShown("mini", false, false)).toBe(false);
    expect(bigFaceShown("hidden", false, false)).toBe(false);
  });
});

describe("frontClick", () => {
  it("skips the click that brings the window forward, also when its focus event comes late", () => {
    expect(frontClick(1000, 0, 0, true)).toBe(false);
    expect(frontClick(5000, 4000, 3000, true)).toBe(true); // pointerdown before the focus event
    expect(frontClick(5000, 4000, 4900, true)).toBe(true); // just after the focus event
    expect(frontClick(5000, 4000, 4100, true)).toBe(false); // focused by a key long before: a real click
    expect(frontClick(5000, 0, 0, false)).toBe(true);
  });
});

describe("mayAutoFloat (owner 2026-12-22)", () => {
  const base = { setting: "busy" as const, size: "full" as const, ownOpen: false, floatOpen: false, busy: true };
  it("floats the big face while it talks, listens or works", () => {
    expect(mayAutoFloat(base)).toBe(true);
    expect(mayAutoFloat({ ...base, size: "docked" })).toBe(true);
    expect(mayAutoFloat({ ...base, busy: false })).toBe(false);
    expect(mayAutoFloat({ ...base, busy: false, setting: "always" })).toBe(true);
  });
  it("never when it is small, hidden by the user, already out, or switched off", () => {
    expect(mayAutoFloat({ ...base, size: "mini" })).toBe(false);
    expect(mayAutoFloat({ ...base, size: "hidden" })).toBe(false);
    expect(mayAutoFloat({ ...base, ownOpen: true })).toBe(false);
    expect(mayAutoFloat({ ...base, floatOpen: true })).toBe(false);
    expect(mayAutoFloat({ ...base, setting: "off" })).toBe(false);
  });
});
