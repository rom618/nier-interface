import { describe, expect, it } from "vitest";
import type { ConversationEvent, Item, Thread, Topic } from "../api/types";
import { byWaiting, deriveStates, groupOf, topicSubtitle, waitingSince, workerTurnUpdate } from "./threads";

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
    expect(groupOf(topic([{ ...th(1), state: "your-turn" }]), [])).toBe("turn");
    expect(groupOf(topic([{ ...th(1), state: "your-turn" }, { ...th(2), state: "working" }]), [])).toBe("working");
    expect(groupOf(topic([{ ...th(1), state: "your-turn" }]), [blocking])).toBe("needs");
  });
});

describe("waiting age and slot subtitle", () => {
  const turnThread = (id: number, title = "t"): Thread => ({ ...th(id), title, state: "your-turn" });
  const reply = (id: number, thread: number, ts: number): ConversationEvent => ({ id, thread_id: thread, seq: id, ts, kind: "assistant_text", role: "assistant", body: { text: "x" } });
  it("a needs-you topic waits since its oldest open blocking item", () => {
    const items: Item[] = [{ ...blocking, id: 2, created: 500 }, { ...blocking, id: 3, created: 200 }, { ...blocking, id: 4, created: 100, closed: { line: "", fail: false, blocking: true, log: [] } }];
    expect(waitingSince(topic([th(1)]), items, {})).toBe(200);
  });
  it("an unread reply waits since the last assistant line of the store, else the topic's last activity", () => {
    const t = { ...topic([turnThread(1), turnThread(2)]), last_activity: 900 };
    const local: ConversationEvent = { ...reply(-1, 1, 9999) };
    expect(waitingSince(t, [], { 1: [reply(10, 1, 300), reply(11, 1, 400), local] })).toBe(400);
    expect(waitingSince({ ...t, threads: [turnThread(2)] }, [], {})).toBe(900);
    expect(waitingSince({ ...t, last_activity: 0, threads: [turnThread(2)] }, [], {})).toBeNull();
  });
  it("a working or idle topic has no waiting age", () => {
    expect(waitingSince(topic([{ ...th(1), state: "working" }, turnThread(2)]), [], {})).toBeNull();
    expect(waitingSince(topic([th(1)]), [], {})).toBeNull();
  });
  it("the subtitle is the open thread's title, or the goal when the title repeats the name", () => {
    const t = { ...topic([{ ...th(1), title: "a" }, { ...th(2), title: "backup timer" }]), goal: "keep the NAS safe" };
    expect(topicSubtitle(t, 2)).toBe("backup timer");
    expect(topicSubtitle(t, 1)).toBe("keep the NAS safe");
    expect(topicSubtitle(t, undefined)).toBe("keep the NAS safe");
    expect(topicSubtitle({ ...t, goal: "" }, 1)).toBe("");
  });
});

describe("your turn order", () => {
  it("puts the topic waiting longest first", () => {
    const turn = (id: number, name: string, last: number): Topic => ({ ...topic([{ ...th(id * 10), topic_id: id, state: "your-turn" }]), id, name, last_activity: last });
    const list = [turn(1, "new", 900), turn(2, "old", 100), turn(3, "mid", 500)];
    expect(byWaiting(list, [], {}).map((t) => t.name)).toEqual(["old", "mid", "new"]);
    const reply: ConversationEvent = { id: 5, thread_id: 10, seq: 1, ts: 50, kind: "assistant_text", role: "assistant", body: { text: "x" } };
    expect(byWaiting(list, [], { 10: [reply] }).map((t) => t.name)).toEqual(["new", "old", "mid"]);
  });
});
