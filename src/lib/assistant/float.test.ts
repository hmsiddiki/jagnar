import { describe, expect, it } from "vitest";
import { onFace, readFloatPos, viewAskOf, windowFraction } from "./float";

describe("floating face", () => {
  it("takes clicks on the face only", () => {
    expect(onFace(0.5, 0.47, false)).toBe(true);
    expect(onFace(0.5, 0.15, false)).toBe(true); // forehead
    expect(onFace(0.03, 0.03, false)).toBe(false); // corner: goes through
    expect(onFace(0.97, 0.5, false)).toBe(false); // beside the head
    expect(onFace(-0.1, 0.5, false)).toBe(false); // outside the window
  });

  it("takes clicks on the buttons' strip only while they show", () => {
    expect(onFace(0.3, 0.95, false)).toBe(false);
    expect(onFace(0.3, 0.95, true)).toBe(true);
    expect(onFace(0.1, 0.95, true)).toBe(false);
  });

  it("turns the mouse on the screen into a place in the window", () => {
    expect(windowFraction({ x: 150, y: 250 }, { x: 100, y: 200 }, { width: 100, height: 200 })).toEqual({
      fx: 0.5,
      fy: 0.25,
    });
  });

  it("reads the voice's view asks, old and new", () => {
    expect(viewAskOf({ view: "float" })).toBe("float");
    expect(viewAskOf({ view: "back" })).toBe("back");
    expect(viewAskOf({ view: "fullscreen" })).toBe("fullscreen");
    expect(viewAskOf({ view: "window" })).toBe("window");
    expect(viewAskOf({ view: "compact" })).toBe("compact");
    expect(viewAskOf({ view: "big" })).toBe("big");
    expect(viewAskOf({ view: "nonsense" })).toBe("show");
    expect(viewAskOf({ show: false })).toBe("hide");
    expect(viewAskOf({ show: true })).toBe("show");
    expect(viewAskOf({ view: "nonsense" })).toBe("show");
  });

  it("reads a saved place, or nothing when it is broken", () => {
    expect(readFloatPos('{"x":10,"y":-20}')).toEqual({ x: 10, y: -20 });
    expect(readFloatPos(null)).toBeNull();
    expect(readFloatPos("{bad")).toBeNull();
    expect(readFloatPos('{"x":"1","y":2}')).toBeNull();
  });
});
