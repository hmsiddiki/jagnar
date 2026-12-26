import { describe, expect, it, vi } from "vitest";
import { voice } from "./voice.svelte";

// Windows voice log 2026-12-26: every open window keeps its own voice store, and each handed the same stuck screen
// job to Claude Code, logged it and spoke. The core marks one window as lead on each event; only the lead acts.
type Ev = { ev: string; [k: string]: unknown };
const send = (e: Ev) => (voice as unknown as { handle(e: Ev): void }).handle(e);
const stuck = (id: string, lead?: boolean): Ev => ({
  ev: "do",
  id,
  goal: "Open the Inner IT Facebook page",
  state: "failed",
  stuck: "no_progress",
  steps: 2,
  ...(lead === undefined ? {} : { lead }),
});

describe("one window acts on voice events", () => {
  it("a window that is not the lead only shows a stuck job: no log line, no hand-off", () => {
    const log = vi.spyOn(voice, "logTurn").mockImplementation(() => {});
    const seat = vi.spyOn(voice, "seat").mockReturnValue({ none: "test" });
    send(stuck("j1", false));
    expect(log).not.toHaveBeenCalled();
    expect(seat).not.toHaveBeenCalled();
    expect(voice.doing).toBeNull();
    log.mockRestore();
    seat.mockRestore();
  });

  it("the lead logs the job once and hands it on", () => {
    const log = vi.spyOn(voice, "logTurn").mockImplementation(() => {});
    const seat = vi.spyOn(voice, "seat").mockReturnValue({ none: "test" });
    send(stuck("j2", true));
    expect(log).toHaveBeenCalledTimes(1);
    expect(log.mock.calls[0][1]).toBe("job failed");
    expect(seat).toHaveBeenCalledTimes(1);
    log.mockRestore();
    seat.mockRestore();
  });

  it("an event without the mark (an older core) is still acted on", () => {
    const log = vi.spyOn(voice, "logTurn").mockImplementation(() => {});
    const seat = vi.spyOn(voice, "seat").mockReturnValue({ none: "test" });
    send(stuck("j3"));
    expect(log).toHaveBeenCalledTimes(1);
    expect(seat).toHaveBeenCalledTimes(1);
    log.mockRestore();
    seat.mockRestore();
  });
});
