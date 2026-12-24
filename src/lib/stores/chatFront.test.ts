import { describe, expect, it } from "vitest";
import { change, listenAsks, nextAsk, trackRequest, usesScreen, type AskEvent } from "./chatFront";
import { parseReply } from "./voice.svelte";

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
    expect(usesScreen('{"type":"tool_use","name":"Edit","input":{"file_path":"mcp__jagnar__screen_look"}}')).toBe(
      false,
    );
  });

  it("keeps a chat's open requests until each is answered or allowed by itself", () => {
    const heard: AskEvent[] = [];
    const stop = listenAsks((e) => heard.push(e));
    const ask = (rid: string) =>
      JSON.stringify({
        type: "control_request",
        request_id: rid,
        request: { subtype: "can_use_tool", tool_name: "Bash", input: { command: "ls" } },
      });
    trackRequest("c1", ask("r1"));
    trackRequest("c1", ask("r2"));
    expect(nextAsk("c1")?.rid).toBe("r1");
    trackRequest("c1", JSON.stringify({ type: "jagnar_permission", request_id: "r1", allow: true, auto: true }));
    expect(nextAsk("c1")?.rid).toBe("r2");
    expect(heard).toEqual([{ kind: "gone", session: "c1", rid: "r1" }]);
    trackRequest("c1", JSON.stringify({ type: "jagnar_permission", request_id: "r2", allow: false }));
    expect(nextAsk("c1")).toBeNull();
    stop();
  });

  it("reads the voice's pick of a choice", () => {
    expect(parseReply('{"do":"pick","answer":"Green"}')).toEqual({ do: "pick", answer: "Green" });
  });
});
