import { describe, it, expect, beforeEach } from "vitest";
import { ui } from "./ui.svelte";

// PLAN-VOICE-HANDS 28, owner 2026-12-22: Tasks and Reminders have their own Organiser page, not a Settings tab.
describe("the Organiser page routing", () => {
  beforeEach(() => {
    ui.view = "editor";
    ui.settings = null;
    ui.organiserTab = "reminders";
  });

  it("show(reminders) and show(tasks) open the Organiser at that tab and close Settings", () => {
    ui.openSettings("agents");
    ui.show("tasks");
    expect(ui.view).toBe("organiser");
    expect(ui.organiserTab).toBe("tasks");
    expect(ui.settings).toBeNull();
    ui.show("reminders");
    expect(ui.view).toBe("organiser");
    expect(ui.organiserTab).toBe("reminders");
  });

  it("openOrganiser picks the tab, and keeps the last one when none is given", () => {
    ui.openOrganiser("today");
    expect(ui.organiserTab).toBe("today");
    ui.openOrganiser();
    expect(ui.organiserTab).toBe("today");
    expect(ui.view).toBe("organiser");
  });

  it("the other former settings views still open Settings", () => {
    ui.show("memory");
    expect(ui.settings).toBe("memory");
    expect(ui.view).toBe("editor");
  });
});
