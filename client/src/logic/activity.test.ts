import { describe, expect, it } from "vitest";
import type { Activity } from "../api/types";
import { catchUpText } from "./activity";

const base: Activity = { thread_id: 1, running: true, verb: "Catching up", started: 0, elapsed_ms: 0, tokens: 0, tools: [], queued: 0 };

describe("catchUpText", () => {
  it("is null for a normal activity", () => {
    expect(catchUpText({ ...base, verb: "Reading a.rs" })).toBeNull();
    expect(catchUpText({ ...base, catch_up: null })).toBeNull();
  });

  it("shows the share of the bytes read, rounded down and never above 100", () => {
    expect(catchUpText({ ...base, catch_up: { done: 0, total: 1000 } })).toBe("Catching up\u2026 0%");
    expect(catchUpText({ ...base, catch_up: { done: 429, total: 1000 } })).toBe("Catching up\u2026 42%");
    expect(catchUpText({ ...base, catch_up: { done: 1200, total: 1000 } })).toBe("Catching up\u2026 100%");
  });

  it("shows no percentage when there is nothing to read", () => {
    expect(catchUpText({ ...base, catch_up: { done: 0, total: 0 } })).toBe("Catching up\u2026");
  });
});
