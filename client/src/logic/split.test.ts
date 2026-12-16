import { describe, expect, it } from "vitest";
import type { Thread, Topic } from "../api/types";
import { eventIdOfKey, movableThreads, rangeLabel, splitParts, splitReady } from "./split";

const th = (id: number): Thread => ({ id, topic_id: 1, parent_thread_id: null, title: `t${id}`, base: "active", state: "idle", last_line: "", depth: 0, archived: false, last_activity: 0, engine: "claude-code" });
const topic = (kind: Topic["kind"]): Topic => ({ id: 1, name: "big", kind, state: "active", folder: "", perm_mode: "auto", goal: "", doc_page: "", notes: "", open_items: 0, needs_you: false, started: true, default_engine: "claude-code", last_activity: 0, threads: [th(1), th(2)] });

describe("split sheet", () => {
  it("sends one part with only what was chosen", () => {
    expect(splitParts({ name: " part ", goal: " ", threads: [], range: { thread_id: 1, from_event: 40 } })).toEqual([{ name: "part", range: { thread_id: 1, from_event: 40 } }]);
    expect(splitParts({ name: "part", goal: "why", threads: [2], range: null })).toEqual([{ name: "part", goal: "why", threads: [2] }]);
  });
  it("needs a name and something to move", () => {
    expect(splitReady({ name: "", goal: "", threads: [2], range: null })).toBe(false);
    expect(splitReady({ name: "x", goal: "", threads: [], range: null })).toBe(false);
    expect(splitReady({ name: "x", goal: "", threads: [], range: { thread_id: 1, from_event: 3 } })).toBe(true);
  });
  it("offers the other threads, none of Chat's", () => {
    expect(movableThreads(topic("area"), 1).map((t) => t.id)).toEqual([2]);
    expect(movableThreads(topic("area"), null).map((t) => t.id)).toEqual([1, 2]);
    expect(movableThreads(topic("chat"), null)).toEqual([]);
  });
  it("labels the first message and reads event ids from block keys", () => {
    expect(rangeLabel("\n  Fix the footer\nmore")).toBe("Fix the footer");
    expect(rangeLabel("x".repeat(70))).toBe(`${"x".repeat(57)}...`);
    expect(eventIdOfKey("e42")).toBe(42);
    expect(eventIdOfKey("e-3")).toBeNull();
    expect(eventIdOfKey("d1")).toBeNull();
  });
});
