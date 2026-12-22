import { describe, expect, it } from "vitest";
import { voice } from "./voice.svelte";

// The chat's microphone uses the voice's listener but is not the voice; a chat the voice ran keeps the face busy.
type Ev = { ev: string; [k: string]: unknown };
const send = (e: Ev) => (voice as unknown as { handle(e: Ev): void }).handle(e);

describe("face and the chat's microphone", () => {
  it("does not listen, think or keep the words while the chat's microphone dictates", () => {
    (voice as unknown as { status: unknown }).status = { settings: { on: true } };
    const lines = voice.lines.length;
    send({ ev: "listening", why: "dictate:main" });
    expect(voice.state).toBe("listening");
    expect(voice.assistantMode).toBe("idle");
    send({ ev: "partial", text: "fix the" });
    send({ ev: "heard", text: "fix the header" });
    expect(voice.assistantMode).toBe("idle");
    expect(voice.heard).toBe("");
    expect(voice.lines.length).toBe(lines);
    send({ ev: "idle" });
    send({ ev: "listening", why: "wake" });
    expect(voice.assistantMode).toBe("listening");
    send({ ev: "idle" });
  });

  it("shows working while a chat the voice ran works", () => {
    (voice as unknown as { status: unknown }).status = { settings: { on: true } };
    send({ ev: "idle" });
    voice.chatBegan();
    expect(voice.assistantMode).toBe("working");
    send({ ev: "listening", why: "wake" });
    expect(voice.assistantMode).toBe("listening");
    send({ ev: "idle" });
    voice.chatEnded();
    expect(voice.assistantMode).toBe("idle");
    voice.chatEnded();
    expect(voice.chatsWorking).toBe(0);
  });
});
