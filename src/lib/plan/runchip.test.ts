import { describe, expect, it } from "vitest";
import { runChipModel } from "./runchip";

describe("runChipModel", () => {
  it("shows the model of the step's last attempt", () => {
    expect(runChipModel("claude-sonnet-5-5", "claude-opus-5-5", "claude-opus-5-5")).toBe("claude-sonnet-5-5");
  });
  it("a working step with no attempt yet shows its own model, not the run-wide one another lane set", () => {
    expect(runChipModel(undefined, "claude-sonnet-5-5", "claude-opus-5-5")).toBe("claude-sonnet-5-5");
  });
  it("falls back to the run's model only when the step has none", () => {
    expect(runChipModel(undefined, null, "claude-opus-5-5")).toBe("claude-opus-5-5");
  });
});
