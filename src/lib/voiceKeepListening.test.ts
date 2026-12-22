import { describe, expect, it } from "vitest";
import { KeepListening, OFF_LINE, ON_LINE, QUIET_MS, START_MS } from "./voiceKeepListening";

const MIN = 60_000;

function clock() {
  let t = 1_000_000;
  return { now: () => t, go: (ms: number) => (t += ms) };
}

describe("keep listening by itself", () => {
  it("three wakes within five minutes switch it on, saying so once", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    expect(k.wake(false)).toBeNull();
    c.go(2 * MIN);
    expect(k.wake(false)).toBeNull();
    c.go(2 * MIN);
    expect(k.wake(false)).toMatchObject({ stay: true, by: "often", say: ON_LINE });
  });

  it("two wakes, or three spread over more than five minutes, leave it off", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    expect(k.wake(false)).toBeNull();
    c.go(3 * MIN);
    expect(k.wake(false)).toBeNull();
    c.go(3 * MIN);
    // The first wake is more than five minutes back now: only two count.
    expect(k.wake(false)).toBeNull();
  });

  it("wakes while it is already on do not count", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    k.wake(true);
    k.wake(true);
    expect(k.wake(false)).toBeNull();
  });

  it("switched on by being called often, ten quiet minutes switch it off again", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    k.wake(false);
    k.wake(false);
    k.wake(false);
    c.go(QUIET_MS - 1);
    expect(k.tick(true, "often")).toBeNull();
    c.go(1);
    expect(k.tick(true, "often")).toMatchObject({ stay: false, by: "", say: OFF_LINE });
  });

  it("talk meant for it keeps the quiet from counting", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    c.go(8 * MIN);
    k.talk();
    c.go(8 * MIN);
    expect(k.tick(true, "often")).toBeNull();
    c.go(2 * MIN);
    expect(k.tick(true, "often")).not.toBeNull();
  });

  it("switched on by the user it is never timed out, nor when who switched it is not known", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    c.go(5 * QUIET_MS);
    expect(k.tick(true, "user")).toBeNull();
    expect(k.tick(true, "")).toBeNull();
  });

  it("off, nothing is switched", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    c.go(5 * QUIET_MS);
    expect(k.tick(false, "often")).toBeNull();
  });

  it("a chat run by voice switches it on and holds it while it runs, however quiet", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    expect(k.jobStart(false)).toMatchObject({ stay: true, by: "job", say: ON_LINE });
    c.go(START_MS - 1);
    k.jobBegan();
    c.go(3 * QUIET_MS);
    expect(k.tick(true, "job")).toBeNull();
    k.jobEnd();
    c.go(QUIET_MS - 1);
    expect(k.tick(true, "job")).toBeNull();
    c.go(1);
    expect(k.tick(true, "job")).toMatchObject({ stay: false, say: OFF_LINE });
  });

  it("a chat started with keep listening on says nothing and changes nothing, and holds an often switch", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    expect(k.jobStart(true)).toBeNull();
    k.jobBegan();
    c.go(2 * QUIET_MS);
    expect(k.tick(true, "often")).toBeNull();
    expect(k.tick(true, "user")).toBeNull();
  });

  it("two chats: it holds until both have ended", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    k.jobStart(false);
    k.jobStart(true);
    k.jobBegan();
    k.jobBegan();
    k.jobEnd();
    c.go(2 * QUIET_MS);
    expect(k.tick(true, "job")).toBeNull();
    k.jobEnd();
    k.jobEnd(); // never below none
    expect(k.jobs).toBe(0);
    c.go(QUIET_MS);
    expect(k.tick(true, "job")).not.toBeNull();
  });

  it("the user saying stop ends it all: running chats no longer hold, wakes count afresh", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    k.jobStart(false);
    k.wake(false);
    k.wake(false);
    k.userSwitched();
    expect(k.jobs).toBe(0);
    expect(k.wake(false)).toBeNull();
    c.go(QUIET_MS);
    expect(k.tick(true, "job")).not.toBeNull();
  });

  it("started with it already on from before, the quiet counts from the start", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    expect(k.tick(true, "often")).toBeNull();
    c.go(QUIET_MS);
    expect(k.tick(true, "often")).not.toBeNull();
  });

  it("a chat whose turn never begins within two minutes no longer holds it (quiet counts from its start)", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    k.jobStart(false);
    c.go(START_MS - 1);
    expect(k.tick(true, "job")).toBeNull();
    expect(k.jobs).toBe(1);
    c.go(1);
    expect(k.tick(true, "job")).toBeNull();
    expect(k.jobs).toBe(0);
    c.go(QUIET_MS - START_MS);
    expect(k.tick(true, "job")).toMatchObject({ stay: false, say: OFF_LINE });
  });

  it("a late start begins the right chat: the one not begun yet, and an ended chat removes a begun one", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    k.jobStart(false, true); // dictating: going at once
    k.jobStart(true);
    c.go(START_MS);
    k.tick(true, "job");
    // The chat never began and was let go; the dictation still holds.
    expect(k.jobs).toBe(1);
    c.go(5 * QUIET_MS);
    expect(k.tick(true, "job")).toBeNull();
    k.jobEnd();
    expect(k.jobs).toBe(0);
  });

  it("dictation held for an hour stays on until it ends", () => {
    const c = clock();
    const k = new KeepListening(c.now);
    expect(k.jobStart(false, true)).toMatchObject({ stay: true, by: "job" });
    c.go(60 * MIN);
    expect(k.tick(true, "job")).toBeNull();
  });
});
