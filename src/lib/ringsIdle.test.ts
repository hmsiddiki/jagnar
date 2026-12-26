import { describe, expect, it } from "vitest";
import rings from "./components/AssistantRings.svelte?raw";

// Owner 2026-12-27: Windows used 8.5 % with the window open; the always-turning rings kept the screen redrawing.
describe("the face rings rest with Jagnar", () => {
  it("stand still while idle and turn only while busy", () => {
    expect(rings).toMatch(/\.rings:not\(\.busy\) \.spin\s*\{\s*animation-play-state:\s*paused;/);
  });
});
