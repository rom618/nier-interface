import { describe, expect, it } from "vitest";
import type { SubAgent } from "../api/types";
import { activeOf, agentTimeTitle, elapsedOf } from "./agentTree";

const agent = (over: Partial<SubAgent>): SubAgent => ({
  id: "1-a", thread_id: 1, type: "Explore", desc: "a", prompt: "", model: "haiku", effort: "", depth: 1, state: "running", started: 0, ended: null, active_ms: 60_000, active_until: null, last_active: 0, turns: 1,
  tokens: 0, input_tokens: 0, output_tokens: 0, cache_read_tokens: 0, cache_write_tokens: 0, background: false, now: "", ...over,
});

describe("active time", () => {
  it("adds the time since the last line only while a running agent is mid-turn", () => {
    expect(activeOf(agent({ active_until: 100_000 }), 130_000)).toBe(90);
    expect(activeOf(agent({}), 130_000)).toBe(60);
    expect(activeOf(agent({ state: "done", active_until: 100_000 }), 130_000)).toBe(60);
    expect(elapsedOf(agent({ state: "done", ended: 120_000 }), 500_000)).toBe(120);
  });

  it("says in the tooltip when it started, how long it was active and elapsed, and its last activity", () => {
    const title = agentTimeTitle(agent({ turns: 3, last_active: 110_000 }), 130_000);
    expect(title.split("\n")).toEqual(["Started 2m 10s ago", "Active 1m 0s over 3 turns, elapsed 2m 10s", "Last activity 20s ago"]);
    expect(agentTimeTitle(agent({}), 130_000)).not.toContain("Last activity");
  });
});
