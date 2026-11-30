import { describe, expect, it } from "vitest";
import type { ProposalView } from "../api/types";
import { canAccept, groupProposals } from "../components/Sort";

const p = (id: number, action: string): ProposalView => ({ id, run_id: 1, topic_id: id, topic: `t${id}`, action, reason: "", state: "pending", created: 0 });

describe("sort proposals", () => {
  it("groups by action in a fixed order and drops empty groups", () => {
    const g = groupProposals([p(1, "rename"), p(2, "area"), p(3, "area"), p(4, "archive")]);
    expect(g.map((x) => [x.action, x.items.length])).toEqual([["area", 2], ["archive", 1], ["rename", 1]]);
  });
  it("thread_of, merge_into and rename need a target", () => {
    expect(canAccept("thread_of", " ")).toBe(false);
    expect(canAccept("rename", "x")).toBe(true);
    expect(canAccept("archive", "")).toBe(true);
  });
});
