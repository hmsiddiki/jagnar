import { afterEach, describe, expect, it, vi } from "vitest";
import { listenerNow, pickListener, resetForTests, systemDictate, withWords, type Recognition } from "./dictation";

let last: FakeRec | null = null;
class FakeRec implements Recognition {
  lang = "";
  continuous = true;
  interimResults = true;
  onresult: Recognition["onresult"] = null;
  onerror: Recognition["onerror"] = null;
  onend: Recognition["onend"] = null;
  onaudiostart: Recognition["onaudiostart"] = null;
  started = false;
  constructor() {
    last = this;
  }
  start() {
    this.started = true;
  }
  stop() {
    this.onend?.();
  }
  abort() {}
}

function handlers() {
  return { onText: vi.fn(), onHearing: vi.fn(), onDone: vi.fn(), onFallback: vi.fn() };
}

afterEach(() => {
  vi.unstubAllGlobals();
  resetForTests();
  last = null;
});

describe("the chat's microphone picks its listener (step 57)", () => {
  it("uses the system's recognition where the window has it, the helper elsewhere", () => {
    expect(pickListener({ os: "macos", hasSystem: true, systemFailed: false })).toBe("system");
    expect(pickListener({ os: "linux", hasSystem: false, systemFailed: false })).toBe("helper");
    expect(pickListener({ os: "macos", hasSystem: true, systemFailed: true })).toBe("helper");
    // Windows' webview has the API but no service behind it.
    expect(pickListener({ os: "windows", hasSystem: true, systemFailed: false })).toBe("helper");
  });

  it("finds the window's recognition under either name", () => {
    expect(listenerNow("macos")).toBe("helper");
    vi.stubGlobal("webkitSpeechRecognition", FakeRec);
    expect(listenerNow("macos")).toBe("system");
  });

  it("puts the heard words in once listening ends, in the window's language", () => {
    vi.stubGlobal("webkitSpeechRecognition", FakeRec);
    const h = handlers();
    systemDictate("en-GB", h);
    expect(last?.started).toBe(true);
    expect(last?.lang).toBe("en-GB");
    expect(last?.continuous).toBe(false);
    last?.onaudiostart?.();
    expect(h.onHearing).toHaveBeenCalled();
    last?.onresult?.({ results: [[{ transcript: "add a test " }], [{ transcript: "for login" }]] });
    last?.onend?.();
    expect(h.onText).toHaveBeenCalledWith("add a test for login");
    expect(h.onDone).toHaveBeenCalledOnce();
    expect(h.onFallback).not.toHaveBeenCalled();
  });

  it("ends without words when nothing was said; stop ends it too", () => {
    vi.stubGlobal("webkitSpeechRecognition", FakeRec);
    const h = handlers();
    const d = systemDictate("en-US", h);
    last?.onerror?.({ error: "no-speech" });
    d?.stop();
    expect(h.onText).not.toHaveBeenCalled();
    expect(h.onDone).toHaveBeenCalledOnce();
    expect(listenerNow("macos")).toBe("system");
  });

  it("hands over to the helper when the system listener cannot work, and is not tried again", () => {
    vi.stubGlobal("webkitSpeechRecognition", FakeRec);
    const h = handlers();
    systemDictate("en-US", h);
    last?.onerror?.({ error: "service-not-allowed" });
    last?.onend?.();
    expect(h.onFallback).toHaveBeenCalledWith("service-not-allowed");
    expect(h.onDone).not.toHaveBeenCalled();
    expect(listenerNow("macos")).toBe("helper");
  });

  it("hands over when starting throws", () => {
    vi.stubGlobal(
      "webkitSpeechRecognition",
      class extends FakeRec {
        start() {
          throw new Error("blocked");
        }
      },
    );
    const h = handlers();
    systemDictate("en-US", h);
    expect(h.onFallback).toHaveBeenCalled();
    expect(listenerNow("linux")).toBe("helper");
  });

  it("adds words to the draft after a space", () => {
    expect(withWords("", " hi ")).toBe("hi");
    expect(withWords("Fix this.  ", "And that")).toBe("Fix this. And that");
    expect(withWords("keep", "  ")).toBe("keep");
  });
});
