import { describe, expect, it } from "vitest";
import {
  bigFaceShown,
  columnFloatStep,
  frontClick,
  contentChange,
  contentKey,
  pickAfterOpen,
  layerSize,
  mayAutoFloat,
  miniSpot,
  RECENT_MS,
  stageChips,
  stageFit,
  talkRoom,
  type LayerInput,
} from "./layer";

const NOW = 10_000_000;
const base: LayerInput = {
  enabled: true,
  ownWindowOpen: false,
  handPick: null,
  grown: false,
  busy: false,
  consoleShown: true,
  viewing: false,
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

describe("a file or picture opened in the work area (owner 2026-12-22)", () => {
  it("one key for what the work area shows: a file or picture tab, or any view; nothing for an empty editor", () => {
    expect(contentKey("editor", "p1::pictures/cat.png", true)).toBe("editor:p1::pictures/cat.png");
    expect(contentKey("editor", null, false)).toBeNull();
    expect(contentKey("editor", "p1::a.ts", false)).toBeNull();
    expect(contentKey("plan", null, false)).toBe("plan");
    expect(contentKey("preview", null, false)).toBe("preview");
    expect(contentKey("organiser", null, false)).toBe("organiser");
    expect(contentKey("notes", null, false)).toBe("notes"); // a later view is content without a change here
  });

  it("steps the face aside to Mini from Full or Docked, and gives the size back when it closes", () => {
    expect(layerSize(at({ viewing: true }))).toBe("mini");
    expect(layerSize(at({ viewing: true, busy: true }))).toBe("mini");
    expect(layerSize(at({ viewing: true, used: { plan: NOW - 1000, console: 0 } }))).toBe("mini");
    expect(layerSize(at({ viewing: false }))).toBe("full");
    expect(layerSize(at({ viewing: false, busy: true }))).toBe("docked");
  });

  it("a hand pick always wins, and a Mini grown by hand stays grown", () => {
    expect(layerSize(at({ viewing: true, handPick: "full" }))).toBe("full");
    expect(layerSize(at({ viewing: true, handPick: "docked" }))).toBe("docked");
    expect(layerSize(at({ viewing: true, grown: true }))).toBe("full");
  });
});

describe("the work column turned off floats the face (owner 2026-12-22)", () => {
  const base = {
    workShown: false,
    wasShown: true,
    size: "full" as const,
    ownOpen: false,
    floatOpen: false,
    columnFloated: false,
  };
  it("floats out a face that would show, whatever its size", () => {
    expect(columnFloatStep(base)).toBe("float");
    expect(columnFloatStep({ ...base, size: "mini" })).toBe("float");
    expect(columnFloatStep({ ...base, size: "docked" })).toBe("float");
  });
  it("not when hidden by hand or switched off, in its own window, or already floating", () => {
    expect(columnFloatStep({ ...base, size: "hidden" })).toBeNull();
    expect(columnFloatStep({ ...base, ownOpen: true })).toBeNull();
    expect(columnFloatStep({ ...base, floatOpen: true })).toBeNull();
  });
  it("comes back when the column is on again, only if it floated for that reason", () => {
    const on = { ...base, workShown: true, wasShown: false, size: "hidden" as const, floatOpen: true };
    expect(columnFloatStep({ ...on, columnFloated: true })).toBe("back");
    expect(columnFloatStep({ ...on, columnFloated: false })).toBeNull();
    expect(columnFloatStep({ ...on, columnFloated: true, floatOpen: false })).toBeNull();
  });
  it("does nothing while the column does not change", () => {
    expect(columnFloatStep({ ...base, wasShown: false })).toBeNull();
    expect(columnFloatStep({ ...base, workShown: true })).toBeNull();
  });
});

describe("stage layout at its size (owner 2026-12-22)", () => {
  it("big spaces keep the cards, face and talk side by side", () => {
    expect(stageFit(1400, 800, false)).toBe("wide");
    expect(stageFit(1100, 800, false)).toBe("wide");
    expect(stageFit(0, 0, false)).toBe("wide");
  });
  it("narrow windows stack chips, face and talk; low wide ones put the talk beside the face", () => {
    expect(stageFit(600, 800, false)).toBe("stack");
    expect(stageFit(900, 800, false)).toBe("stack");
    expect(stageFit(1200, 400, false)).toBe("side");
  });
  it("stacked, the talk is a small log strip at the bottom and the face takes the rest (owner 2026-12-22)", () => {
    expect(talkRoom("stack", 860)).toBe(172);
    expect(talkRoom("stack", 300)).toBe(72);
    expect(talkRoom("side", 400)).toBe(400);
    expect(talkRoom("wide", 800)).toBe(800);
  });
  it("docked never puts the cards over the face", () => {
    expect(stageFit(560, 256, true)).toBe("side");
    expect(stageChips("side", 560, 256, true)).toBe(true);
    expect(stageChips("side", 340, 170, true)).toBe(false);
    expect(stageChips("stack", 600, 800, false)).toBe(true);
    expect(stageChips("wide", 1400, 800, false)).toBe(false);
  });
});

describe("anything opened in the work area moves the big face to Mini (owner 2026-12-22)", () => {
  it("a change of content is an opening; at start, or while saved tabs come back, it is not", () => {
    expect(contentChange("plan", "editor:p1::pictures/cat.png")).toBe("opened");
    expect(contentChange("editor:p1::a.ts", "plan")).toBe("opened"); // clicking Plan shrinks the face too
    expect(contentChange(null, "preview")).toBe("opened");
    expect(contentChange("editor:p1::a.png", null)).toBe("closed");
    expect(contentChange(undefined, "plan")).toBe("start");
    expect(contentChange(null, "editor:p1::a.ts", true)).toBe("start");
    expect(contentChange("plan", "plan")).toBe("same");
  });

  it("bug: a picture opened after Full was picked by hand stayed behind the face; a big hand pick now gives way", () => {
    // before the fix the hand pick stayed and won over the picture
    const pick = pickAfterOpen("full", false);
    expect(pick).toBeNull();
    expect(layerSize(at({ viewing: true, handPick: pick }))).toBe("mini");
    expect(pickAfterOpen("docked", false)).toBeNull();
    expect(pickAfterOpen("mini", false)).toBe("mini");
    expect(pickAfterOpen("hidden", false)).toBe("hidden");
    expect(pickAfterOpen("full", true)).toBe("full"); // full screen stays
  });
});

describe("the app starting with the work column off (owner 2026-12-22)", () => {
  it("counts as turning it off: the face floats, unless hidden, in its own window or already floating", () => {
    const start = { workShown: false, wasShown: true, ownOpen: false, floatOpen: false, columnFloated: false };
    expect(columnFloatStep({ ...start, size: "full" })).toBe("float");
    expect(columnFloatStep({ ...start, size: "hidden" })).toBeNull();
    expect(columnFloatStep({ ...start, size: "hidden", ownOpen: true })).toBeNull();
    expect(columnFloatStep({ ...start, size: "hidden", floatOpen: true })).toBeNull();
  });
});
