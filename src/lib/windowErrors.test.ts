import { describe, expect, it } from "vitest";
import { errorLine } from "./windowErrors";

describe("window errors (F51)", () => {
  it("keeps the kind, the message and the stack, cut short", () => {
    const e = new TypeError("x is undefined");
    const line = errorLine("error", e);
    expect(line.startsWith("error: TypeError: x is undefined")).toBe(true);
    expect(errorLine("unhandled promise", "a".repeat(5000)).length).toBe(2000);
  });
});
