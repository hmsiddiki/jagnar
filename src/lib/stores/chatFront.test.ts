import { describe, expect, it } from "vitest";
import { change, usesScreen } from "./chatFront";

describe("chat front", () => {
  it("tells a chat that starts and stops waiting, once each", () => {
    expect(change(false, "waiting")).toBe("waiting");
    expect(change(true, "waiting")).toBeNull();
    expect(change(true, "running")).toBe("answered");
    expect(change(true, "stopped")).toBe("answered");
    expect(change(false, "running")).toBeNull();
  });

  it("knows a chat that uses the screen from its tool calls and permission asks", () => {
    expect(usesScreen('{"type":"tool_use","name":"mcp__jagnar__screen_look","input":{}}')).toBe(true);
    expect(usesScreen('{"request":{"subtype":"can_use_tool","tool_name": "mcp__jagnar__screen_act"}}')).toBe(true);
    expect(usesScreen('{"type":"tool_use","name":"Edit","input":{"file_path":"mcp__jagnar__screen_look"}}')).toBe(false);
  });
});
