import { describe, expect, it } from "vitest";
import { GUARD_NEEDED, cleanCode, codeReady, deviceTryEnd, guardText, guardWhy, needsCode } from "./guard";

describe("the guard's code box", () => {
  it("shows on the guarded machine's answer only", () => {
    expect(needsCode(`${GUARD_NEEDED}: this machine asks for the code`)).toBe(true);
    expect(needsCode("Connection refused.")).toBe(false);
    expect(needsCode(undefined)).toBe(false);
  });

  it("opens a guarded account device on its not connected screen, where the box is", () => {
    // Picked from Your devices, a guarded device that asks for the code is shown (its screen has the box); any other
    // failure stays a line on the list.
    expect(deviceTryEnd(`${GUARD_NEEDED}: this machine asks for the code`)).toBe("show");
    expect(deviceTryEnd("Connection refused.")).toBe("list");
    expect(deviceTryEnd(undefined)).toBe("list");
  });

  it("says why without the core's marker", () => {
    expect(guardWhy(`${GUARD_NEEDED}: The code is not right.`)).toBe("The code is not right.");
    expect(guardWhy(GUARD_NEEDED)).toContain("authenticator app");
  });

  it("takes 6 digits, spaces allowed", () => {
    expect(codeReady("123 456")).toBe(true);
    expect(cleanCode("123 456")).toBe("123456");
    expect(codeReady("12345")).toBe(false);
    expect(codeReady("12a456")).toBe(false);
  });

  it("says the setting in one line", () => {
    expect(guardText({ on: false, mode: "hours", hours: 8 })).toContain("without a code");
    expect(guardText({ on: true, mode: "hours", hours: 8 })).toContain("8 hours");
    expect(guardText({ on: true, mode: "every", hours: 8 })).toContain("every time");
  });
});
