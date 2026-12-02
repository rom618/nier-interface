import { describe, expect, it } from "vitest";
import type { Item, Thread, Topic } from "../api/types";
import { deriveStates, groupOf, workerTurnUpdate } from "./threads";

const th = (id: number, base: Thread["base"] = "active"): Thread => ({ id, topic_id: 1, parent_thread_id: null, title: "t", base, state: "idle", last_line: "", depth: 0 });
const topic = (threads: Thread[], state: Topic["state"] = "active"): Topic => ({ id: 1, name: "a", kind: "area", state, folder: "", engine: "Claude Code", perm_mode: "auto", goal: "", doc_page: "", notes: "", open_items: 0, needs_you: false, started: true, last_activity: 0, threads });
const blocking: Item = { id: 1, kind: "permission", text: "", short: "", topic_id: 1, thread_id: 1, blocking: true, created: 0 };

describe("thread state derivation", () => {
  it("blocked beats working beats your turn", () => {
    const t = [topic([th(1), th(2), th(3), th(4)])];
    const out = deriveStates(t, [blocking], { 1: "working", 2: "working" }, { 3: true });
    expect(out[0].threads.map((x) => x.state)).toEqual(["needs-you", "working", "your-turn", "idle"]);
  });
  it("keeps paused and done", () => {
    const out = deriveStates([topic([th(1, "paused"), th(2, "done")])], [blocking], {}, {});
    expect(out[0].threads.map((x) => x.state)).toEqual(["paused", "done"]);
  });
  it("returns the same objects when nothing changed", () => {
    const t = [topic([th(1)])];
    expect(deriveStates(t, [], {}, {})).toBe(t);
  });
  it("a worker leaving working does not guess the unread mark (the server knows the read position); a new turn clears it", () => {
    expect(workerTurnUpdate("working", "warm", {}, 7)[7]).toBeUndefined();
    expect(workerTurnUpdate("warm", "working", { 7: true }, 7)[7]).toBe(false);
  });
  it("groups topics by state", () => {
    expect(groupOf(topic([th(1, "paused")]), [])).toBe("paused");
    expect(groupOf(topic([th(1)], "done"), [])).toBe("done");
    expect(groupOf(topic([th(1)]), [blocking])).toBe("needs");
    expect(groupOf(topic([th(1)]), [])).toBe("recent");
  });
});
