import { describe, expect, it } from "vitest";
import { updateLine } from "./Settings";

const base = { enabled: true, current: "a", latest: "b", available: true };

describe("updateLine", () => {
  it("is empty without a state or while running or done", () => {
    expect(updateLine(base)).toBeNull();
    expect(updateLine({ ...base, state: { state: "running", build: "b", step: "x", at: 1 } })).toBeNull();
    expect(updateLine({ ...base, state: { state: "done", build: "b", step: "done", at: 1 } })).toBeNull();
  });

  it("names a failed or rolled back update with its error", () => {
    expect(updateLine({ ...base, state: { state: "failed", build: "b", step: "verify", error: "verify: bad sum", at: 1 } })).toBe("Update failed: verify: bad sum");
    expect(updateLine({ ...base, state: { state: "rolled_back", build: "b", step: "health", at: 1 } })).toBe("Update rolled back: health");
  });
});
